//! Full-scale benchmark with a bulk-loaded file, concurrent bounded queries,
//! independent writers and point subscriptions. Defaults match RFC scale.
use calamus::{Database,Generation,tree::Tree,plan::{Expr,Query,plan},exec::execute,reactive::{Subscription,QueryEvent}};
use std::{hint::black_box,sync::{Arc,Barrier},time::{Instant,Duration}};
fn setting(name:&str,default:usize)->usize{std::env::var(name).ok().and_then(|s|s.parse().ok()).filter(|&n|n>0).unwrap_or(default)}
fn key(n:usize)->Vec<u8>{let mut k=b"assignment/".to_vec();k.extend((n as u64).to_be_bytes());k}
fn report(name:&str,mut values:Vec<Duration>){
    values.sort_unstable();let p=|n:usize|values[(values.len()*n).div_ceil(100)-1].as_secs_f64()*1e6;
    println!("{name}: n={} p50={:.2}us p95={:.2}us p99={:.2}us",values.len(),p(50),p(95),p(99));
}
fn main(){
    let rows=setting("CALAMUS_SCALE_ROWS",1_000_000);
    let readers=setting("CALAMUS_SCALE_READERS",64);let writers=setting("CALAMUS_SCALE_WRITERS",16);
    let subscriptions=setting("CALAMUS_SCALE_SUBSCRIPTIONS",1000);let rounds=setting("CALAMUS_SCALE_ROUNDS",16);
    println!("scale rows={rows} readers={readers} writers={writers} subscriptions={subscriptions} rounds={rounds} os={} arch={} cpus={}",std::env::consts::OS,std::env::consts::ARCH,std::thread::available_parallelism().map_or(1,usize::from));
    let path=std::env::temp_dir().join(format!("calamus-scale-{}-{}.db",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let start=Instant::now();let mut tree=Tree::create_file(&path).unwrap();
    tree.bulk_load_sorted((0..rows).map(|n|(key(n),vec![n as u8;96]))).unwrap();
    tree.publish(Generation(1)).unwrap();
    println!("bulk seed: {:.3}s file_bytes={}",start.elapsed().as_secs_f64(),std::fs::metadata(&path).unwrap().len());
    let db=Database::from_tree(tree).unwrap();
    let watched=b"fanout".to_vec();
    let p=plan(Query{predicate:Expr::KeyEq(watched.clone()),limit:Some(1)});
    let mut subs:Vec<_>=(0..subscriptions).map(|_|Subscription::subscribe(db.clone(),p.clone()).unwrap()).collect();
    for sub in &mut subs{assert!(matches!(sub.recv().unwrap(),QueryEvent::Snapshot{..}));}
    let barrier=Arc::new(Barrier::new(readers+writers));
    let start=Instant::now();
    let (queries,points,commits)=std::thread::scope(|scope|{
        let mut rs=Vec::new();let mut ws=Vec::new();
        for n in 0..readers{
            let db=db.clone();let barrier=Arc::clone(&barrier);
            rs.push(scope.spawn(move||{
                let mut queries=Vec::new();let mut points=Vec::new();
                for i in 0..rounds{
                    barrier.wait();
                    let snapshot=db.snapshot().unwrap();
                    let t=Instant::now();black_box(snapshot.tree().get(&key((i*7919+n)%rows)).unwrap());points.push(t.elapsed());
                    let q=plan(Query{predicate:Expr::KeyPrefix(b"assignment/".to_vec()),limit:Some(50)});
                    let t=Instant::now();black_box(execute(&snapshot,&q).unwrap());queries.push(t.elapsed());
                }
                (queries,points)
            }));
        }
        for n in 0..writers{
            let db=db.clone();let barrier=Arc::clone(&barrier);
            ws.push(scope.spawn(move||{
                let mut samples=Vec::new();
                for i in 0..rounds{
                    barrier.wait();
                    let mut tx=db.begin().unwrap();
                    let mut k=b"writer/".to_vec();k.extend((n as u64).to_be_bytes());
                    tx.put(k,vec![i as u8;96]).unwrap();
                    let t=Instant::now();tx.commit().unwrap();samples.push(t.elapsed());
                }samples
            }));
        }
        let(mut queries,mut points)=(Vec::new(),Vec::new());
        for h in rs{let(q,p)=h.join().unwrap();queries.extend(q);points.extend(p);}
        let commits=ws.into_iter().flat_map(|h|h.join().unwrap()).collect();(queries,points,commits)
    });
    println!("concurrent elapsed {:.3}s",start.elapsed().as_secs_f64());
    report("bounded indexed query under concurrent mutations",queries);report("point lookup under concurrent mutations",points);report("durable commit",commits);
    let t=Instant::now();let mut tx=db.begin().unwrap();tx.put(watched,vec![1]).unwrap();tx.commit().unwrap();
    let mut latencies=Vec::new();
    for sub in &mut subs{assert!(matches!(sub.recv().unwrap(),QueryEvent::Delta(_)|QueryEvent::ResetRequired{..}));latencies.push(t.elapsed());}
    report("commit-to-consumer delivery (sequential drain)",latencies);
    println!("group stats {:?}; final bytes={}",db.group_stats().unwrap(),std::fs::metadata(&path).unwrap().len());
    drop(subs);drop(db);let start=Instant::now();let reopened=Database::open_file(&path).unwrap();assert_eq!(reopened.snapshot().unwrap().tree().len(),rows+writers+1);
    println!("recovery {:.3}s",start.elapsed().as_secs_f64());drop(reopened);std::fs::remove_file(path).unwrap();
}
