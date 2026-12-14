//! Caller-led bounded group commit. A single leader serializes publication;
//! snapshot acquisition is not blocked by page construction or fsync.
use crate::{Change, Database, Generation, History, Key, Pin, ReadSet, Snapshot, TreeError, TxnError, Value};
use std::{collections::{BTreeMap, VecDeque}, sync::{Condvar, Mutex, mpsc}, time::Duration};

const MAX_BATCH: usize = 32;
type Reply = mpsc::Sender<Result<Generation, TxnError>>;

pub(crate) struct Pending {
    pub base: Generation,
    pub pin: Pin,
    pub id: u64,
    pub reads: ReadSet,
    pub writes: BTreeMap<Key, Option<Value>>,
}

struct Request { pending: Pending, reply: Reply }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GroupStats {
    pub publications: u64,
    pub committed_transactions: u64,
    pub largest_batch: usize,
    pub last_batch: usize,
}

#[derive(Default)]
pub(crate) struct Leadership { running: bool }
impl Leadership {
    pub fn claim(&mut self) -> bool {
        if self.running { return false; }
        self.running = true;
        true
    }
    pub fn finish(&mut self) { self.running = false; }
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Request>,
    leadership: Leadership,
    stats: GroupStats,
}

#[derive(Default)]
pub(crate) struct Coordinator {
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Database {
    pub fn group_stats(&self) -> Result<GroupStats, TxnError> {
        Ok(self.queue.queue.lock().map_err(|_| TxnError::Poisoned)?.stats)
    }

    pub(crate) fn submit(&self, pending: Pending) -> Result<Generation, TxnError> {
        let (reply, result) = mpsc::channel();
        let mut q = self.queue.queue.lock().map_err(|_| TxnError::Poisoned)?;
        q.pending.push_back(Request { pending, reply });
        loop {
            match result.try_recv() {
                Ok(result) => return result,
                Err(mpsc::TryRecvError::Disconnected) => return Err(TxnError::Poisoned),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if !q.leadership.claim() {
                q = self.queue.wake.wait(q).map_err(|_| TxnError::Poisoned)?;
                continue;
            }
            // Coalescing window grows under observed contention; skip when full.
            let wait = if self.durable && q.pending.len() < MAX_BATCH {
                40 + 15 * q.stats.last_batch.min(16) as u64
            } else { 0 };
            drop(q);
            if wait != 0 { std::thread::sleep(Duration::from_micros(wait)); }
            q = self.queue.queue.lock().map_err(|_| TxnError::Poisoned)?;
            let count = q.pending.len().min(MAX_BATCH);
            let batch: Vec<_> = q.pending.drain(..count).collect();
            drop(q);
            let committed = self.process_group(batch);
            q = self.queue.queue.lock().map_err(|_| TxnError::Poisoned)?;
            if committed != 0 {
                q.stats.publications += 1;
                q.stats.committed_transactions += committed as u64;
                q.stats.largest_batch = q.stats.largest_batch.max(committed);
            }
            q.stats.last_batch = committed;
            q.leadership.finish();
            self.queue.wake.notify_all();
        }
    }

    fn process_group(&self, requests: Vec<Request>) -> usize {
        // The queue excludes other publishing leaders. Begin/snapshot may
        // continue against the previous committed root during materialization.
        let staged = (|| {
            let mut state = self.state.lock().map_err(|_| TxnError::Poisoned)?;
            state.current.tree.ensure_usable()?;
            // Reserving the end event before I/O is conservative: later begins
            // may gain extra real-time edges, never lose a required edge.
            state.event = state.event.checked_add(1).ok_or(TxnError::GenerationExhausted)?;
            Ok::<_, TxnError>((state.current.clone(), state.history.clone(), state.scheduler.clone(), state.event))
        })();
        let (mut current, mut history, mut scheduler, end) = match staged {
            Ok(staged) => staged,
            Err(error) => {
                let detail = format!("{error:?}");
                let uncertain = matches!(error, TxnError::Tree(TreeError::PublicationUncertain));
                for req in requests { let _ = req.reply.send(Err(TxnError::GroupPublication { uncertain, detail: detail.clone() })); }
                return 0;
            }
        };
        let first = current.generation.next();
        let mut accepted = Vec::new();
        let mut dirty_count = 0;
        let mut changed_keys = std::collections::BTreeSet::new();
        for Request { pending, reply } in requests {
            let Pending { base, pin, id, reads, writes } = pending;
            let dirty = !writes.is_empty();
            let keys: Vec<_> = writes.keys().cloned().collect();
            // Stage graph changes separately: a failed materialization must
            // not retain a vertex or dependency for an aborted transaction.
            let mut graph = scheduler.clone();
            let result = (|| {
                if let Some(graph) = &mut graph {
                    let generation = if dirty { Some(current.generation.next().ok_or(TxnError::GenerationExhausted)?) } else { None };
                    graph.accept(id, end, base, generation, &reads, &writes).map_err(|_| TxnError::SerializationCycle { transaction: id })?;
                }
                if dirty { stage(&mut current, &mut history, base, reads, writes, scheduler.is_none()) } else { Ok(base) }
            })();
            match result {
                Ok(generation) => { scheduler = graph; dirty_count += usize::from(dirty); changed_keys.extend(keys); accepted.push((reply, pin, generation)); },
                Err(error) => { let _ = reply.send(Err(error)); }
            }
        }
        if accepted.is_empty() { return 0; }
        let publish = (|| {
            // Bounded collection work per group, before acknowledgement.
            if dirty_count != 0 { current.tree.reclaim_step(32)?; }
            if self.durable && dirty_count != 0 {
                let (prefix,parts)=history.encode_feed_segments()?;
                current.tree.publish_feed_segments(first.expect("accepted generation exists"),current.generation,&prefix,&parts)?;
            }
            Ok::<(), TreeError>(())
        })();
        if let Err(error) = publish {
            let uncertain = matches!(error, TreeError::PublicationUncertain);
            let detail = format!("{error:?}");
            for (reply, _, _) in accepted { let _ = reply.send(Err(TxnError::GroupPublication { uncertain, detail: detail.clone() })); }
            return 0;
        }
        // All accepted roots and feed entries become visible atomically.
        let count = dirty_count;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.current = current;
        state.history = history;
        state.scheduler = scheduler;
        if dirty_count != 0 { state.watchers.notify(&changed_keys); }
        for (reply, pin, generation) in accepted {
            drop(pin);
            let _ = reply.send(Ok(generation));
        }
        state.prune();
        count
    }
}

fn stage(current: &mut Snapshot, history: &mut History, base: Generation,
    reads: ReadSet, writes: BTreeMap<Key, Option<Value>>, validate_occ: bool) -> Result<Generation, TxnError> {
    if validate_occ && let Some((kind, key)) = history.conflict(base, &reads, &writes) {
        return Err(TxnError::Conflict { base, current: current.generation, kind, key });
    }
    let generation = current.generation.next().ok_or(TxnError::GenerationExhausted)?;
    let mut tree = current.tree.clone();
    let mut changes = Vec::with_capacity(writes.len());
    for (key, value) in &writes {
        let before = match value {
            Some(value) => tree.insert(key.clone(), value.clone())?,
            None => tree.remove(key)?,
        };
        if before.as_ref() != value.as_ref() {
            changes.push(Change { key: key.clone(), before, after: value.clone() });
        }
    }
    *current = Snapshot { generation, tree };
    history.record(generation, reads, writes.into_keys().collect(), changes);
    Ok(generation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Transaction, ChangeFeed};

    fn request(tx: Transaction) -> (Request, mpsc::Receiver<Result<Generation, TxnError>>) {
        let Transaction { snapshot, pin, id, reads, writes, .. } = tx;
        let (reply, result) = mpsc::channel();
        (Request { pending: Pending { base: snapshot.generation, pin, id, reads: reads.into_inner().unwrap(), writes }, reply }, result)
    }

    #[test]
    fn one_group_validates_intra_batch_and_reopens_feed() {
        let path = std::env::temp_dir().join(format!("calamus-group-{}-{}.db", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        {
            let db = Database::create_file(&path).unwrap();
            let mut a = db.begin().unwrap();
            let mut b = db.begin().unwrap();
            let mut c = db.begin().unwrap();
            a.put(b"x".to_vec(), vec![1]).unwrap();
            b.put(b"y".to_vec(), vec![2]).unwrap();
            c.put(b"x".to_vec(), vec![3]).unwrap();
            let (a, ar) = request(a);
            let (b, br) = request(b);
            let (c, cr) = request(c);
            assert_eq!(db.process_group(vec![a,b,c]), 2);
            assert_eq!(ar.recv().unwrap().unwrap(), Generation(1));
            assert_eq!(br.recv().unwrap().unwrap(), Generation(2));
            assert!(matches!(cr.recv().unwrap(), Err(TxnError::Conflict { .. })));
        }
        {
            let db = Database::open_file(&path).unwrap();
            assert_eq!(db.snapshot().unwrap().generation(), Generation(2));
            let ChangeFeed::Batches(batches) = db.changes_since(Generation(0)).unwrap() else { panic!("feed was not recovered") };
            assert_eq!(batches.len(), 2);
            assert_eq!(batches[0].changes[0].key, b"x");
            assert_eq!(batches[1].changes[0].key, b"y");
        }
        std::fs::remove_file(path).unwrap();
    }
}
