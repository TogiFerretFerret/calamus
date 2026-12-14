//! Dependency-free benchmark harness. No threshold assertions: report
//! environment and distributions rather than treating a CI smoke run as an SLA.
use calamus::{Database, exec::execute, plan::{Expr, Query, plan}};
use std::{hint::black_box, sync::{Arc, Barrier}, time::{Duration, Instant}};

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|s| s.parse().ok()).filter(|&n| n > 0).unwrap_or(default)
}
fn key(i: usize) -> Vec<u8> {
    let mut key = b"assignment/".to_vec();
    key.extend_from_slice(&(i as u64).to_be_bytes());
    key
}
fn report(name: &str, mut samples: Vec<Duration>, elapsed: Duration) {
    samples.sort_unstable();
    let n = samples.len();
    let quantile = |p: usize| samples[(n * p).div_ceil(100).saturating_sub(1).min(n-1)].as_secs_f64()*1e6;
    println!("{name}: n={n} p50={:.2}us p95={:.2}us p99={:.2}us max={:.2}us throughput={:.1}/s",
        quantile(50), quantile(95), quantile(99), quantile(100), n as f64 / elapsed.as_secs_f64().max(1e-9));
}

fn main() {
    let rows = setting("CALAMUS_BENCH_ROWS", 10_000);
    let reads = setting("CALAMUS_BENCH_READS", 20_000);
    let writers = setting("CALAMUS_BENCH_WRITERS", 16).min(64);
    let file_writes = setting("CALAMUS_BENCH_FILE_WRITES", 64);
    let readers = setting("CALAMUS_BENCH_READERS", 8).min(128);
    println!("calamus workload: os={} arch={} cpus={} rows={rows} reads={reads} readers={readers} writers={writers}",
        std::env::consts::OS, std::env::consts::ARCH, std::thread::available_parallelism().map_or(1,usize::from));
    let db = Database::default();
    let setup = Instant::now();
    for start in (0..rows).step_by(256) {
        let mut tx = db.begin().unwrap();
        for i in start..(start+256).min(rows) {
            tx.put(key(i), vec![i as u8; 96]).unwrap();
        }
        tx.commit().unwrap();
    }
    println!("memory setup: {:.3}s", setup.elapsed().as_secs_f64());
    let snapshot = db.snapshot().unwrap();
    for i in 0..reads.min(rows) { black_box(snapshot.tree().get(&key(i)).unwrap()); }
    let start = Instant::now();
    let mut times = Vec::with_capacity(reads);
    for i in 0..reads {
        let key = key(i.wrapping_mul(7919) % rows);
        let t = Instant::now();
        black_box(snapshot.tree().get(&key).unwrap());
        times.push(t.elapsed());
    }
    report("warm point lookup / memory / pinned snapshot", times, start.elapsed());
    let query = plan(Query { predicate: Expr::KeyPrefix(b"assignment/".to_vec()), limit: Some(50) });
    black_box(execute(&snapshot,&query).unwrap());
    let start = Instant::now();
    let mut times = Vec::new();
    for _ in 0..(reads/20).max(1) {
        let t = Instant::now();
        black_box(execute(&snapshot,&query).unwrap());
        times.push(t.elapsed());
    }
    report("bounded prefix query (50 rows) / memory", times, start.elapsed());
    drop(snapshot);

    let barrier = Arc::new(Barrier::new(readers+writers));
    let start = Instant::now();
    let (read_times,write_times) = std::thread::scope(|scope| {
        let mut read_handles = Vec::new();
        let mut write_handles = Vec::new();
        for r in 0..readers {
            let db = db.clone();
            let barrier = Arc::clone(&barrier);
            read_handles.push(scope.spawn(move || {
                barrier.wait();
                let mut samples = Vec::new();
                for i in 0..(reads/readers).max(1) {
                    let key = key((i.wrapping_mul(7919)+r) % rows);
                    let t = Instant::now();
                    let tx = db.begin().unwrap();
                    black_box(tx.get(&key).unwrap());
                    tx.commit().unwrap();
                    samples.push(t.elapsed());
                }
                samples
            }));
        }
        for w in 0..writers {
            let db = db.clone();
            let barrier = Arc::clone(&barrier);
            write_handles.push(scope.spawn(move || {
                barrier.wait();
                let mut samples = Vec::new();
                for i in 0..(reads/20/writers).max(1) {
                    let t = Instant::now();
                    let mut tx = db.begin().unwrap();
                    let mut key = b"writer/".to_vec();
                    key.extend_from_slice(&(w as u64).to_be_bytes());
                    tx.put(key, vec![i as u8; 96]).unwrap();
                    tx.commit().unwrap();
                    samples.push(t.elapsed());
                }
                samples
            }));
        }
        (read_handles.into_iter().flat_map(|h|h.join().unwrap()).collect(),
         write_handles.into_iter().flat_map(|h|h.join().unwrap()).collect())
    });
    let elapsed = start.elapsed();
    report("mixed point transaction / memory",read_times,elapsed);
    report("mixed write transaction / memory",write_times,elapsed);

    let path = std::env::temp_dir().join(format!("calamus-bench-{}-{}.db",std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let db = Database::create_file(&path).unwrap();
    let barrier = Arc::new(Barrier::new(writers));
    let start = Instant::now();
    let times = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for w in 0..writers {
            let db = db.clone();
            let barrier = Arc::clone(&barrier);
            handles.push(scope.spawn(move || {
                let mut samples = Vec::new();
                for i in 0..file_writes {
                    let mut tx = db.begin().unwrap();
                    let mut key = b"durable/".to_vec();
                    key.extend_from_slice(&(w as u64).to_be_bytes());
                    tx.put(key,vec![i as u8;96]).unwrap();
                    barrier.wait();
                    let t = Instant::now();
                    tx.commit().unwrap();
                    samples.push(t.elapsed());
                }
                samples
            }));
        }
        handles.into_iter().flat_map(|h|h.join().unwrap()).collect()
    });
    report("durable file commit / synchronized writers",times,start.elapsed());
    println!("group stats: {:?}", db.group_stats().unwrap());
    println!("file bytes: {}", std::fs::metadata(&path).unwrap().len());
    drop(db);
    let start = Instant::now();
    let reopened = Database::open_file(&path).unwrap();
    println!("recovery: {:.3}ms generation={}", start.elapsed().as_secs_f64()*1000.0,reopened.snapshot().unwrap().generation().0);
    drop(reopened);
    std::fs::remove_file(path).unwrap();
}
