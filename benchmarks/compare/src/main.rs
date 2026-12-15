//! External benchmark adapters are isolated from the Calamus workspace.
use std::{hint::black_box,path::Path,time::{Duration,Instant}};
use redb::{ReadableTable,TableDefinition};
const TABLE:TableDefinition<&[u8],&[u8]>=TableDefinition::new("records");
fn key(i:usize)->[u8;8]{(i as u64).to_be_bytes()}
fn measure(name:&str,n:usize,mut f:impl FnMut(usize)){
    let mut samples:Vec<Duration>=Vec::with_capacity(n);
    for i in 0..n{let start=Instant::now();f(i);samples.push(start.elapsed());}
    samples.sort_unstable();
    println!("{name}: n={n} p50={:.2}us p99={:.2}us",samples[(n-1)/2].as_secs_f64()*1e6,samples[(n*99).div_ceil(100)-1].as_secs_f64()*1e6);
}
fn calamus(path:&Path,n:usize,reads:usize,writes:usize){
    let mut tree=calamus::tree::Tree::create_file(path).unwrap();
    tree.bulk_load_sorted((0..n).map(|i|(key(i).to_vec(),vec![7;96]))).unwrap();
    tree.publish(calamus::Generation(1)).unwrap();let db=calamus::Database::from_tree(tree).unwrap();
    measure("calamus point",reads,|i|{let s=db.snapshot().unwrap();black_box(s.tree().get(&key(i%n)).unwrap().unwrap());});
    measure("calamus range 50",reads/10,|i|{let s=db.snapshot().unwrap();black_box(s.tree().scan_from(&key(i%n)).take(50).collect::<Result<Vec<_>,_>>().unwrap());});
    measure("calamus durable write",writes,|i|{let mut t=db.begin().unwrap();t.put(key(i%n).to_vec(),vec![8;96]).unwrap();t.commit().unwrap();});
}
fn redb(path:&Path,n:usize,reads:usize,writes:usize){
    let db=redb::Database::create(path).unwrap();let w=db.begin_write().unwrap();
    {let mut t=w.open_table(TABLE).unwrap();for i in 0..n{t.insert(key(i).as_slice(),&[7;96][..]).unwrap();}}w.commit().unwrap();
    measure("redb point",reads,|i|{let r=db.begin_read().unwrap();let t=r.open_table(TABLE).unwrap();black_box(t.get(key(i%n).as_slice()).unwrap().unwrap().value().to_vec());});
    measure("redb range 50",reads/10,|i|{let r=db.begin_read().unwrap();let t=r.open_table(TABLE).unwrap();let lower=key(i%n);let rows:Vec<_>=t.range(lower.as_slice()..).unwrap().take(50).map(|r|{let(k,v)=r.unwrap();(k.value().to_vec(),v.value().to_vec())}).collect();black_box(rows);});
    measure("redb durable write",writes,|i|{let w=db.begin_write().unwrap();{w.open_table(TABLE).unwrap().insert(key(i%n).as_slice(),&[8;96][..]).unwrap();}w.commit().unwrap();});
}
fn sqlite(path:&Path,n:usize,reads:usize,writes:usize){
    let mut db=rusqlite::Connection::open(path).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE records(k BLOB PRIMARY KEY,v BLOB NOT NULL) WITHOUT ROWID;").unwrap();
    let t=db.transaction().unwrap();{let mut q=t.prepare("INSERT INTO records VALUES(?1,?2)").unwrap();for i in 0..n{q.execute(rusqlite::params![key(i).as_slice(),&[7u8;96][..]]).unwrap();}}t.commit().unwrap();
    measure("sqlite point",reads,|i|{let mut q=db.prepare_cached("SELECT v FROM records WHERE k=?1").unwrap();black_box(q.query_row([key(i%n).as_slice()],|r|r.get::<_,Vec<u8>>(0)).unwrap());});
    measure("sqlite range 50",reads/10,|i|{let mut q=db.prepare_cached("SELECT k,v FROM records WHERE k>=?1 ORDER BY k LIMIT 50").unwrap();let rows=q.query_map([key(i%n).as_slice()],|r|Ok((r.get::<_,Vec<u8>>(0)?,r.get::<_,Vec<u8>>(1)?))).unwrap().collect::<Result<Vec<_>,_>>().unwrap();black_box(rows);});
    measure("sqlite durable write",writes,|i|{let t=db.transaction().unwrap();t.execute("UPDATE records SET v=?1 WHERE k=?2",rusqlite::params![&[8u8;96][..],key(i%n).as_slice()]).unwrap();t.commit().unwrap();});
}
fn heed(path:&Path,n:usize,reads:usize,writes:usize){
    std::fs::create_dir(path).unwrap();
    // SAFETY: this benchmark owns a new private directory and never opens
    // the same environment elsewhere or changes its mapped files.
    let env=unsafe{heed::EnvOpenOptions::new().map_size(256*1024*1024).max_dbs(1).open(path)}.unwrap();
    let mut w=env.write_txn().unwrap();let db:heed::Database<heed::types::Bytes,heed::types::Bytes>=env.create_database(&mut w,Some("records")).unwrap();
    for i in 0..n{db.put(&mut w,&key(i),&[7;96]).unwrap();}w.commit().unwrap();
    measure("heed point",reads,|i|{let r=env.read_txn().unwrap();black_box(db.get(&r,&key(i%n)).unwrap().unwrap().to_vec());});
    measure("heed range 50",reads/10,|i|{let r=env.read_txn().unwrap();let lower=key(i%n);let bounds=(std::ops::Bound::Included(lower.as_slice()),std::ops::Bound::Unbounded);let rows:Vec<_>=db.range(&r,&bounds).unwrap().take(50).map(|r|{let(k,v)=r.unwrap();(k.to_vec(),v.to_vec())}).collect();black_box(rows);});
    measure("heed durable write",writes,|i|{let mut w=env.write_txn().unwrap();db.put(&mut w,&key(i%n),&[8;96]).unwrap();w.commit().unwrap();});
}
fn main(){
    let n=std::env::var("ROWS").ok().and_then(|s|s.parse().ok()).unwrap_or(10000usize).max(50);
    let dir=std::env::temp_dir().join(format!("calamus-compare-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir(&dir).unwrap();
    println!("rows={n} value_bytes=96 sequential point/range/commit; OS={} arch={}",std::env::consts::OS,std::env::consts::ARCH);
    for (name,run) in [("calamus",calamus as fn(&Path,usize,usize,usize)),("redb",redb),("sqlite",sqlite),("heed",heed)]{
        let path=dir.join(format!("{name}.db"));run(&path,n,2000,64);let data=if name=="heed"{path.join("data.mdb")}else{path};println!("{name} main_file_bytes={}",std::fs::metadata(data).unwrap().len());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
