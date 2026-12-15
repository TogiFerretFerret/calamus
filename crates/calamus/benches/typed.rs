//! Representative file-backed academic records with concurrent mutation.
use calamus::{CalamusRecord,Database,ManagedCollection,codec::Codec,expr::FieldPredicate,plan::TypedQuery,schema::Index};
use std::{hint::black_box,sync::{Arc,Barrier},time::{Duration,Instant}};
#[derive(CalamusRecord)]
struct Assignment{section:u64,due:i64,complete:bool,title:String}
#[derive(Clone,Copy)]
struct Wire;
impl Codec<Assignment> for Wire{
    type Error=();
    fn encode(&self,r:&Assignment)->Result<Vec<u8>,()>{let mut v=r.section.to_le_bytes().to_vec();v.extend(r.due.to_le_bytes());v.push(u8::from(r.complete));v.extend(r.title.as_bytes());Ok(v)}
    fn decode(&self,b:&[u8])->Result<Assignment,()>{if b.len()<17{return Err(())}Ok(Assignment{section:u64::from_le_bytes(b[..8].try_into().unwrap()),due:i64::from_le_bytes(b[8..16].try_into().unwrap()),complete:b[16]!=0,title:String::from_utf8(b[17..].to_vec()).map_err(|_|())?})}
}
fn setting(name:&str,d:usize)->usize{std::env::var(name).ok().and_then(|s|s.parse().ok()).filter(|&n|n>0).unwrap_or(d)}
fn report(name:&str,mut samples:Vec<Duration>)->f64{
    samples.sort_unstable();let q=|p:usize|samples[(samples.len()*p).div_ceil(100)-1].as_secs_f64()*1e6;
    println!("{name}: n={} p50={:.2}us p99={:.2}us",samples.len(),q(50),q(99));q(99)
}
fn main(){
    let rows=setting("TYPED_ROWS",2000).max(100);let readers=setting("TYPED_READERS",8);let writers=setting("TYPED_WRITERS",4);let rounds=setting("TYPED_ROUNDS",32);
    let path=std::env::temp_dir().join(format!("calamus-typed-{}-{}.db",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let db=Database::create_file(&path).unwrap();
    let mut t=db.begin().unwrap();let c=ManagedCollection::create(&mut t,"assignments","example-v1",Wire,vec![Index{name:"section_due".into(),fields:vec!["section".into(),"due".into()],unique:false}]).unwrap();t.commit().unwrap();
    for start in (0..rows).step_by(128){let mut t=db.begin().unwrap();for i in start..(start+128).min(rows){c.put(&mut t,&(i as u64).to_be_bytes(),&Assignment{section:(i%20) as u64,due:i as i64,complete:false,title:format!("Assignment {i}")}).unwrap();}t.commit().unwrap();}
    let before=db.snapshot().unwrap().tree().storage_stats().unwrap().pager;
    let barrier=Arc::new(Barrier::new(readers+writers));
    let(samples,commits)=std::thread::scope(|scope|{
        let mut rs=Vec::new();let mut ws=Vec::new();
        for r in 0..readers{
            let db=db.clone();let b=Arc::clone(&barrier);
            rs.push(scope.spawn(move||{let mut samples=Vec::new();for i in 0..rounds{
                b.wait();let start=Instant::now();let t=db.begin().unwrap();let c=ManagedCollection::open(&t,"assignments","example-v1",Wire).unwrap();
                let q=TypedQuery::new().filter(Assignment::field_section().eq(((r+i)%20) as u64).and(Assignment::field_due().ge(0))).order_by(Assignment::field_due(),false).limit(50);
                black_box(c.query(&t,&q).unwrap());t.commit().unwrap();samples.push(start.elapsed());
            }samples}));
        }
        for w in 0..writers{
            let db=db.clone();let b=Arc::clone(&barrier);
            ws.push(scope.spawn(move||{let mut samples=Vec::new();for i in 0..rounds{
                b.wait();let start=Instant::now();let mut t=db.begin().unwrap();let c=ManagedCollection::open(&t,"assignments","example-v1",Wire).unwrap();
                let id=(rows+w) as u64;c.put(&mut t,&id.to_be_bytes(),&Assignment{section:w as u64%20,due:rows as i64+i as i64,complete:i%2==0,title:"Local edit".into()}).unwrap();t.commit().unwrap();samples.push(start.elapsed());
            }samples}));
        }
        (rs.into_iter().flat_map(|h|h.join().unwrap()).collect(),ws.into_iter().flat_map(|h|h.join().unwrap()).collect())
    });
    let p99=report("typed query with concurrent durable mutations",samples);report("typed durable commit",commits);
    let after=db.snapshot().unwrap().tree().storage_stats().unwrap().pager;
    println!("typed rows={rows} readers={readers} writers={writers} rounds={rounds} pager bytes read={} written={} flushes={}",after.bytes_read-before.bytes_read,after.bytes_written-before.bytes_written,after.flushes-before.flushes);
    let mut cold=Vec::new();let snapshot=db.snapshot().unwrap();for i in 0..64usize{snapshot.tree().clear_cache().unwrap();let start=Instant::now();let t=db.begin().unwrap();let c=ManagedCollection::open(&t,"assignments","example-v1",Wire).unwrap();black_box(c.get(&t,&((i%rows) as u64).to_be_bytes()).unwrap());cold.push(start.elapsed());}report("engine-cache-cleared typed point (OS cache uncontrolled)",cold);
    drop(snapshot);drop(db);std::fs::remove_file(path).unwrap();
    if let Ok(threshold)=std::env::var("TYPED_P99_US_GATE"){assert!(p99<=threshold.parse::<f64>().unwrap(),"typed latency regression")}
}
