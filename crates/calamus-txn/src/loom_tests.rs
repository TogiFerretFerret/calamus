//! Small synchronization models sharing the real leadership state machine.
//! These do not instrument the filesystem or entire production engine.
use crate::group::Leadership;
use loom::{sync::{Arc, Mutex, Condvar, atomic::{AtomicUsize, Ordering}}, thread};

#[test]
fn queue_leadership_and_wakeup() {
    let mut model = loom::model::Builder::new();
    model.preemption_bound = Some(3);
    model.check(|| {
        #[derive(Default)]
        struct State { leader: Leadership, submitted: usize, completed: usize }
        let state = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let active = Arc::new(AtomicUsize::new(0));
        let mut threads = Vec::new();
        for _ in 0..2 {
            let state = Arc::clone(&state);
            let active = Arc::clone(&active);
            threads.push(thread::spawn(move || {
                let (lock, wake) = &*state;
                let mut q = lock.lock().unwrap();
                q.submitted += 1;
                let ticket = q.submitted;
                loop {
                    if q.completed >= ticket { break; }
                    if !q.leader.claim() {
                        q = wake.wait(q).unwrap();
                        continue;
                    }
                    let batch_end = q.submitted;
                    drop(q);
                    assert_eq!(active.fetch_add(1, Ordering::SeqCst), 0);
                    thread::yield_now();
                    assert_eq!(active.fetch_sub(1, Ordering::SeqCst), 1);
                    q = lock.lock().unwrap();
                    q.completed = batch_end;
                    q.leader.finish();
                    wake.notify_all();
                }
            }));
        }
        for t in threads { t.join().unwrap(); }
        assert_eq!(state.0.lock().unwrap().completed, 2);
    });
}

#[test]
fn snapshot_pin_and_publication_are_atomic() {
    loom::model(|| {
        // The coordinator lock covers snapshot acquisition and generation pin.
        // The publisher may prune only history not needed by a live pin.
        let state = Arc::new(Mutex::new((0usize, None::<usize>, false)));
        let reader_state = Arc::clone(&state);
        let reader = thread::spawn(move || {
            let base = {
                let mut state = reader_state.lock().unwrap();
                let base = state.0;
                state.1 = Some(base);
                base
            };
            thread::yield_now();
            let mut state = reader_state.lock().unwrap();
            if state.0 > base { assert!(state.2, "validation history was lost"); }
            state.1 = None;
        });
        let writer_state = Arc::clone(&state);
        let writer = thread::spawn(move || {
            let mut state = writer_state.lock().unwrap();
            state.0 = 1;
            state.2 = state.1.is_some_and(|base| base < state.0);
        });
        reader.join().unwrap();
        writer.join().unwrap();
    });
}
