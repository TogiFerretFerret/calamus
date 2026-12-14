//! Coarse-grained optimistic transactions with optional durable publication.
//! Concurrent transactions execute on independent snapshots. A writer commits
//! only if its base generation is current; this conservatively rejects all
//! concurrent committed writes, including non-overlapping writes.
//! Read-only transactions serialize at snapshot acquisition.
//! No cross-process coordination, group commit or MVSG validation yet.

use calamus_tree::{Key, Tree, TreeError, Value};
use calamus_types::Generation;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    generation: Generation,
    tree: Tree,
}

impl Snapshot {
    pub fn generation(&self) -> Generation {
        self.generation
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }
}

#[derive(Clone, Default)]
pub struct Database {
    current: Arc<Mutex<Snapshot>>,
}

#[derive(Debug)]
pub enum TxnError {
    Conflict { base: Generation, current: Generation },
    GenerationExhausted,
    Poisoned,
    Tree(TreeError),
}

impl From<TreeError> for TxnError {
    fn from(error: TreeError) -> Self { Self::Tree(error) }
}

pub struct Transaction {
    db: Database,
    snapshot: Snapshot,
    dirty: bool,
}

impl Database {
    /// Attach an exclusively owned tree. Durable trees publish before commit returns.
    pub fn from_tree(tree: Tree) -> Result<Self, TxnError> {
        let generation = tree.durable_generation()?.unwrap_or(Generation(0));
        Ok(Self { current: Arc::new(Mutex::new(Snapshot { generation, tree })) })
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
        let current = self.current.lock().map_err(|_| TxnError::Poisoned)?;
        current.tree.ensure_usable()?;
        Ok(current.clone())
    }

    pub fn begin(&self) -> Result<Transaction, TxnError> {
        Ok(Transaction { db: self.clone(), snapshot: self.snapshot()?, dirty: false })
    }
}

impl Transaction {
    pub fn view(&self) -> &Tree {
        &self.snapshot.tree
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Value>, TxnError> {
        Ok(self.view().get(key)?)
    }

    pub fn put(&mut self, key: Key, value: Value) -> Result<Option<Value>, TxnError> {
        let old = self.snapshot.tree.insert(key, value)?;
        self.dirty = true;
        Ok(old)
    }

    pub fn delete(&mut self, key: &[u8]) -> Result<Option<Value>, TxnError> {
        let old = self.snapshot.tree.remove(key)?;
        self.dirty |= old.is_some();
        Ok(old)
    }

    /// Dropping a transaction is equivalent to aborting it.
    pub fn abort(self) {}

    pub fn commit(mut self) -> Result<Generation, TxnError> {
        self.snapshot.tree.ensure_usable()?;
        let base = self.snapshot.generation;
        if !self.dirty {
            return Ok(base);
        }
        let mut current = self.db.current.lock().map_err(|_| TxnError::Poisoned)?;
        if current.generation != base {
            return Err(TxnError::Conflict { base, current: current.generation });
        }
        self.snapshot.generation = base.next().ok_or(TxnError::GenerationExhausted)?;
        let generation = self.snapshot.generation;
        if self.snapshot.tree.durable_generation()?.is_some() {
            self.snapshot.tree.publish(generation)?;
        }
        *current = self.snapshot;
        Ok(generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_conflicts_and_abort() {
        let db = Database::default();
        let old = db.snapshot().unwrap();
        let mut a = db.begin().unwrap();
        let mut b = db.begin().unwrap();
        a.put(vec![1], vec![2]).unwrap();
        b.put(vec![3], vec![4]).unwrap();
        assert_eq!(a.get(&[1]).unwrap(), Some(vec![2]));
        assert_eq!(a.commit().unwrap(), Generation(1));
        assert!(matches!(b.commit(), Err(TxnError::Conflict { .. })));
        assert_eq!(old.tree().get(&[1]).unwrap(), None);
        let mut c = db.begin().unwrap();
        c.delete(&[1]).unwrap();
        c.abort();
        assert_eq!(db.snapshot().unwrap().tree().get(&[1]).unwrap(), Some(vec![2]));
    }

    #[test]
    fn stale_read_only_commits_at_original_generation() {
        let db = Database::default();
        let read = db.begin().unwrap();
        let mut write = db.begin().unwrap();
        write.put(vec![1], vec![2]).unwrap();
        write.commit().unwrap();
        assert_eq!(read.commit().unwrap(), Generation(0));
    }

    #[test]
    fn prevents_empty_predicate_write_skew() {
        let db = Database::default();
        let mut a = db.begin().unwrap();
        let mut b = db.begin().unwrap();
        assert_eq!(a.view().prefix(b"block/").collect::<Result<Vec<_>, _>>().unwrap().len(), 0);
        assert_eq!(b.view().prefix(b"block/").collect::<Result<Vec<_>, _>>().unwrap().len(), 0);
        a.put(b"block/a".to_vec(), vec![1]).unwrap();
        b.put(b"block/b".to_vec(), vec![1]).unwrap();
        a.commit().unwrap();
        assert!(matches!(b.commit(), Err(TxnError::Conflict { .. })));
    }
}
