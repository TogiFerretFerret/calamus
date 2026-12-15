//! Snapshot transactions with commit-order serializable optimistic validation.
//! Read-only transactions serialize at snapshot acquisition. Dirty transactions
//! validate point/range reads and writes against committed versions newer than
//! their base, rebase a logical overlay, and publish under a coordinator lock.
//! A caller-led commit queue batches logical commits into one durable publication.

mod history;
mod group;
mod watch;
mod backup;
pub use backup::BackupReport;
pub use watch::{CommitWatch, WatchKey};
/// Reserved managed catalog and index namespace.
pub const MANAGED_PREFIX: &[u8] = b"\xffCLM\x01";
mod mvsg;
pub use mvsg::Isolation;
pub use group::GroupStats;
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
    scheduler: Option<mvsg::Scheduler>,
    event: u64,
    watchers: watch::Registry,
}

#[derive(Clone, Default)]
pub struct Database {
    state: Arc<Mutex<State>>,
    queue: Arc<group::Coordinator>,
    durable: bool,
    isolation: Isolation,
}

#[derive(Debug)]
pub enum TxnError {
    Conflict { base: Generation, current: Generation, kind: ConflictKind, key: Key },
    GenerationExhausted,
    Poisoned,
    InvalidRange,
    FutureGeneration,
    RowBudgetExceeded,
    ByteBudgetExceeded,
    ReservedNamespace,
    SubscriptionLimit,
    BackupIo(std::io::Error),
    GroupPublication { uncertain: bool, detail: String },
    SerializationCycle { transaction: u64 },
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
    id: u64,
    reads: Mutex<ReadSet>,
    writes: BTreeMap<Key, Option<Value>>,
}

impl Database {
    /// Attach an exclusively owned tree; durable trees publish before commit returns.
    pub fn from_tree(tree: Tree) -> Result<Self, TxnError> {
        Self::with_isolation(tree, Isolation::CommitOrder)
    }

    pub fn with_isolation(tree: Tree, isolation: Isolation) -> Result<Self, TxnError> {
        let durable = tree.durable_generation()?;
        let generation = durable.unwrap_or(Generation(0));
        let history = History::restore_feed(generation, &tree.durable_feed()?)?;
        Ok(Self { state: Arc::new(Mutex::new(State {
            current: Snapshot { generation, tree }, history, pins: PinRegistry::default(), scheduler: (isolation == Isolation::ExperimentalMvsg).then(mvsg::Scheduler::default), event: 0, watchers: watch::Registry::default(),
        })), queue: Arc::new(group::Coordinator::default()), durable: durable.is_some(), isolation })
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
        state.prune();
        let snapshot = state.current.clone();
        let pin = state.pins.pin(snapshot.generation);
        state.event = state.event.checked_add(1).ok_or(TxnError::GenerationExhausted)?;
        let id = state.event;
        Ok(Transaction { db: self.clone(), snapshot, pin, id, reads: Mutex::new(ReadSet::default()), writes: BTreeMap::new() })
    }

    pub fn experimental_order(&self) -> Result<Option<Vec<u64>>, TxnError> {
        let state = self.state.lock().map_err(|_| TxnError::Poisoned)?;
        Ok(state.scheduler.as_ref().map(mvsg::Scheduler::order))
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

    /// Bounded logical change feed, persisted with durable database roots.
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
        if let Some(scheduler)=&mut self.scheduler { scheduler.compact(cutoff); }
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
        self.range_bounded(lower,upper,usize::MAX)
    }

    pub fn range_bounded(&self, lower:Option<&[u8]>, upper:Option<&[u8]>, max_rows:usize)->Result<Vec<Row>,TxnError>{
        self.range_budgeted(lower,upper,max_rows,usize::MAX)
    }

    pub fn range_budgeted(&self,lower:Option<&[u8]>,upper:Option<&[u8]>,max_rows:usize,max_bytes:usize)->Result<Vec<Row>,TxnError>{
        let mut rows=Vec::new();let mut bytes=0usize;
        self.visit_range(lower,upper,|k,v|{
            if rows.len()>=max_rows{return Err(TxnError::RowBudgetExceeded)}
            bytes=bytes.saturating_add(k.len()).saturating_add(v.len()).saturating_add(std::mem::size_of::<Row>());
            if bytes>max_bytes{return Err(TxnError::ByteBudgetExceeded)}
            rows.push((k,v));Ok(true)
        })?;
        Ok(rows)
    }

    /// Visit ordered visible rows with bounded buffering. Returning false stops
    /// execution, but the entire requested predicate remains registered.
    pub fn visit_range<E:From<TxnError>>(&self,lower:Option<&[u8]>,upper:Option<&[u8]>,mut visit:impl FnMut(Key,Value)->Result<bool,E>)->Result<(),E>{
        if lower.zip(upper).is_some_and(|(lo,hi)|lo>hi){return Err(TxnError::InvalidRange.into())}
        if lower.zip(upper).is_some_and(|(lo,hi)|lo==hi){return Ok(())}
        let range=history::KeyRange{lower:lower.map(<[u8]>::to_vec),upper:upper.map(<[u8]>::to_vec)};
        self.reads.lock().map_err(|_|TxnError::Poisoned)?.ranges.insert(range.clone());
        let mut cursor=lower.map_or_else(||self.snapshot.tree.scan(),|lo|self.snapshot.tree.scan_from(lo)).peekable();
        let mut overlay=self.writes.range::<[u8],_>(range.bounds()).peekable();
        loop{
            if let Some(Err(_))=cursor.peek(){let error=cursor.next().unwrap().unwrap_err();return Err(TxnError::from(error).into())}
            let base=cursor.peek().and_then(|r|r.as_ref().ok()).filter(|(k,_)|upper.is_none_or(|u|k.as_slice()<u));
            let order=match (base,overlay.peek()){
                (None,None)=>break,
                (Some(_),None)=>std::cmp::Ordering::Less,
                (None,Some(_))=>std::cmp::Ordering::Greater,
                (Some((key,_)),Some((other,_)))=>key.cmp(other),
            };
            if order.is_lt(){let(k,v)=cursor.next().unwrap().map_err(TxnError::from)?;if !visit(k,v)?{break}}
            else{
                if order.is_eq(){cursor.next();}
                let(k,v)=overlay.next().unwrap();
                if let Some(v)=v && !visit(k.clone(),v.clone())?{break}
            }
        }
        Ok(())
    }

    pub fn scan(&self) -> Result<Vec<Row>, TxnError> { self.range(None, None) }

    pub fn prefix(&self, prefix: &[u8]) -> Result<Vec<Row>, TxnError> {
        let upper = calamus_key::prefix_end(prefix);
        self.range(Some(prefix), upper.as_deref())
    }

    pub fn prefix_bounded(&self,prefix:&[u8],max_rows:usize)->Result<Vec<Row>,TxnError>{let upper=calamus_key::prefix_end(prefix);self.range_bounded(Some(prefix),upper.as_deref(),max_rows)}

    /// No physical pages are allocated until commit. Return the previous
    /// transaction-visible value and track the read needed to return it.
    pub fn put(&mut self, key: Key, value: Value) -> Result<Option<Value>, TxnError> {
        if key.starts_with(MANAGED_PREFIX) { return Err(TxnError::ReservedNamespace); }
        self.snapshot.tree.validate_entry(&key, &value)?;
        let old = self.get(&key)?;
        self.writes.insert(key, Some(value));
        Ok(old)
    }

    pub fn delete(&mut self, key: &[u8]) -> Result<Option<Value>, TxnError> {
        if key.starts_with(MANAGED_PREFIX) { return Err(TxnError::ReservedNamespace); }
        let old = self.get(key)?;
        if old.is_some() { self.writes.insert(key.to_vec(), None); }
        Ok(old)
    }

    /// Stage a multi-key logical mutation atomically. Validate every entry
    /// and record old versions before changing the overlay.
    pub fn apply_batch(&mut self, writes: BTreeMap<Key, Option<Value>>) -> Result<(), TxnError> {
        if writes.keys().any(|k| k.starts_with(MANAGED_PREFIX)) { return Err(TxnError::ReservedNamespace); }
        self.stage_batch(writes)
    }

    /// Internal cross-crate entry point for catalog and managed record updates.
    /// This is not a security boundary; low-level callers must honor invariants.
    #[doc(hidden)]
    pub fn apply_managed(&mut self, writes: BTreeMap<Key, Option<Value>>) -> Result<(), TxnError> {
        if writes.keys().any(|k| !k.starts_with(MANAGED_PREFIX)) { return Err(TxnError::ReservedNamespace); }
        self.stage_batch(writes)
    }

    fn stage_batch(&mut self, writes: BTreeMap<Key, Option<Value>>) -> Result<(), TxnError> {
        for (key,value) in &writes {
            if let Some(value)=value { self.snapshot.tree.validate_entry(key,value)?; }
            self.get(key)?;
        }
        self.writes.extend(writes);
        Ok(())
    }

    pub fn abort(self) {}

    pub fn commit(self) -> Result<Generation, TxnError> {
        let Self { db, snapshot, pin, id, reads, writes } = self;
        let base = snapshot.generation;
        if writes.is_empty() && db.isolation == Isolation::CommitOrder {
            let mut state = db.state.lock().map_err(|_| TxnError::Poisoned)?;
            state.current.tree.ensure_usable()?;
            drop(pin);
            state.prune();
            return Ok(base);
        }
        let reads = reads.into_inner().map_err(|_| TxnError::Poisoned)?;
        db.submit(group::Pending { base, pin, id, reads, writes })
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod loom_tests;
