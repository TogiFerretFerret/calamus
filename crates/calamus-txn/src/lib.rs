//! Snapshot transactions with commit-order serializable optimistic validation.
//! Read-only transactions serialize at snapshot acquisition. Dirty transactions
//! validate point/range reads and writes against committed versions newer than
//! their base, rebase a logical overlay, and publish under a coordinator lock.
//! No full MVSG scheduling or group commit yet.

mod history;
pub use history::{Change, ChangeBatch, ChangeFeed, ConflictKind, Dependency, DependencyKind, HistoryStats};

use calamus_mvcc::{Pin, PinRegistry};
use calamus_tree::{Key, Row, Tree, TreeError, Value};
use calamus_types::Generation;
use history::{History, ReadSet};
use std::{collections::BTreeMap, sync::{Arc, Mutex}};

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    generation: Generation,
    tree: Tree,
}

impl Snapshot {
    pub fn generation(&self) -> Generation { self.generation }
    pub fn tree(&self) -> &Tree { &self.tree }
}

#[derive(Default)]
struct State {
    current: Snapshot,
    history: History,
    pins: PinRegistry,
}

#[derive(Clone, Default)]
pub struct Database {
    state: Arc<Mutex<State>>,
}

#[derive(Debug)]
pub enum TxnError {
    Conflict { base: Generation, current: Generation, kind: ConflictKind, key: Key },
    GenerationExhausted,
    Poisoned,
    InvalidRange,
    FutureGeneration,
    Tree(TreeError),
}

impl From<TreeError> for TxnError {
    fn from(error: TreeError) -> Self { Self::Tree(error) }
}

pub struct Transaction {
    db: Database,
    snapshot: Snapshot,
    // Pin is acquired atomically with snapshot and remains live through commit.
    pin: Pin,
    reads: Mutex<ReadSet>,
    writes: BTreeMap<Key, Option<Value>>,
}

impl Database {
    /// Attach an exclusively owned tree; durable trees publish before commit returns.
    pub fn from_tree(tree: Tree) -> Result<Self, TxnError> {
        let generation = tree.durable_generation()?.unwrap_or(Generation(0));
        Ok(Self { state: Arc::new(Mutex::new(State {
            current: Snapshot { generation, tree }, history: History::new(generation), pins: PinRegistry::default(),
        })) })
    }

    pub fn create_file(path: impl AsRef<std::path::Path>) -> Result<Self, TxnError> {
        Self::from_tree(Tree::create_file(path)?)
    }

    pub fn open_file(path: impl AsRef<std::path::Path>) -> Result<Self, TxnError> {
        Self::from_tree(Tree::open_file(path)?)
    }

    pub fn reclaim(&self) -> Result<calamus_tree::ReclaimStats, TxnError> {
        Ok(self.snapshot()?.tree.reclaim()?)
    }

    pub fn snapshot(&self) -> Result<Snapshot, TxnError> {
        let state = self.state.lock().map_err(|_| TxnError::Poisoned)?;
        state.current.tree.ensure_usable()?;
        Ok(state.current.clone())
    }

    pub fn begin(&self) -> Result<Transaction, TxnError> {
        let mut state = self.state.lock().map_err(|_| TxnError::Poisoned)?;
        state.current.tree.ensure_usable()?;
        let snapshot = state.current.clone();
        let pin = state.pins.pin(snapshot.generation);
        state.prune();
        Ok(Transaction { db: self.clone(), snapshot, pin, reads: Mutex::new(ReadSet::default()), writes: BTreeMap::new() })
    }

    /// Validation history is bounded by the oldest active transaction, not by
    /// the age of detached read-only Snapshot handles.
    pub fn history_stats(&self) -> Result<HistoryStats, TxnError> {
        let mut state = self.state.lock().map_err(|_| TxnError::Poisoned)?;
        state.prune();
        Ok(state.history.stats(state.pins.oldest()))
    }

    /// Conflict dependencies among retained committed writers; this is a
    /// commit-order diagnostic graph, not a full multiversion serialization graph.
    pub fn dependencies(&self) -> Result<Vec<Dependency>, TxnError> {
        let mut state = self.state.lock().map_err(|_| TxnError::Poisoned)?;
        state.prune();
        Ok(state.history.dependencies())
    }

    /// Volatile, bounded logical change feed. Reopening requires a reset for
    /// older consumers; changes are returned only after successful publication.
    pub fn changes_since(&self, after: Generation) -> Result<ChangeFeed, TxnError> {
        let state = self.state.lock().map_err(|_| TxnError::Poisoned)?;
        state.current.tree.ensure_usable()?;
        if after > state.current.generation { return Err(TxnError::FutureGeneration); }
        Ok(state.history.changes_since(after, state.current.generation))
    }
}

impl State {
    fn prune(&mut self) {
        let cutoff = self.pins.oldest().unwrap_or(self.current.generation);
        self.history.prune(cutoff);
    }
}

impl Transaction {
    pub fn generation(&self) -> Generation { self.snapshot.generation }

    pub fn get(&self, key: &[u8]) -> Result<Option<Value>, TxnError> {
        self.reads.lock().map_err(|_| TxnError::Poisoned)?.points.insert(key.to_vec());
        if let Some(value) = self.writes.get(key) { return Ok(value.clone()); }
        Ok(self.snapshot.tree.get(key)?)
    }

    /// Return rows in [lower, upper). None denotes an unbounded endpoint.
    /// Register the entire predicate, including gaps and empty results.
    pub fn range(&self, lower: Option<&[u8]>, upper: Option<&[u8]>) -> Result<Vec<Row>, TxnError> {
        if lower.zip(upper).is_some_and(|(lo, hi)| lo > hi) { return Err(TxnError::InvalidRange); }
        if lower.zip(upper).is_some_and(|(lo, hi)| lo == hi) { return Ok(Vec::new()); }
        let range = history::KeyRange { lower: lower.map(<[u8]>::to_vec), upper: upper.map(<[u8]>::to_vec) };
        self.reads.lock().map_err(|_| TxnError::Poisoned)?.ranges.insert(range.clone());
        let cursor = lower.map_or_else(|| self.snapshot.tree.scan(), |lo| self.snapshot.tree.scan_from(lo));
        let mut rows = BTreeMap::new();
        for row in cursor {
            let (key, value) = row?;
            if upper.is_some_and(|hi| key.as_slice() >= hi) { break; }
            rows.insert(key, value);
        }
        for (key, value) in self.writes.range::<[u8], _>(range.bounds()) {
            match value {
                Some(value) => { rows.insert(key.clone(), value.clone()); }
                None => { rows.remove(key); }
            }
        }
        Ok(rows.into_iter().collect())
    }

    pub fn scan(&self) -> Result<Vec<Row>, TxnError> { self.range(None, None) }

    pub fn prefix(&self, prefix: &[u8]) -> Result<Vec<Row>, TxnError> {
        let upper = calamus_key::prefix_end(prefix);
        self.range(Some(prefix), upper.as_deref())
    }

    /// No physical pages are allocated until commit. Return the previous
    /// transaction-visible value and track the read needed to return it.
    pub fn put(&mut self, key: Key, value: Value) -> Result<Option<Value>, TxnError> {
        self.snapshot.tree.validate_entry(&key, &value)?;
        let old = self.get(&key)?;
        self.writes.insert(key, Some(value));
        Ok(old)
    }

    pub fn delete(&mut self, key: &[u8]) -> Result<Option<Value>, TxnError> {
        let old = self.get(key)?;
        if old.is_some() { self.writes.insert(key.to_vec(), None); }
        Ok(old)
    }

    pub fn abort(self) {}

    pub fn commit(self) -> Result<Generation, TxnError> {
        let Self { db, snapshot, pin, reads, writes } = self;
        let base = snapshot.generation;
        let mut state = db.state.lock().map_err(|_| TxnError::Poisoned)?;
        state.current.tree.ensure_usable()?;
        if writes.is_empty() {
            drop(pin);
            state.prune();
            return Ok(base);
        }
        let reads = reads.into_inner().map_err(|_| TxnError::Poisoned)?;
        let current = state.current.generation;
        if let Some((kind, key)) = state.history.conflict(base, &reads, &writes) {
            drop(pin);
            state.prune();
            return Err(TxnError::Conflict { base, current, kind, key });
        }
        let generation = current.next().ok_or(TxnError::GenerationExhausted)?;
        // Reclamation before materialization cannot turn a successful commit
        // into an apparent failure. This is periodic, not a latency bound.
        if generation.0.is_multiple_of(64) { state.current.tree.reclaim()?; }
        let mut tree = state.current.tree.clone();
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
        if tree.durable_generation()?.is_some() { tree.publish(generation)?; }
        state.current = Snapshot { generation, tree };
        state.history.record(generation, reads, writes.into_keys().collect(), changes);
        drop(pin);
        state.prune();
        Ok(generation)
    }
}

#[cfg(test)]
mod tests;
