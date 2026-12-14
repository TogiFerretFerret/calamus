//! Append-only, page-backed copy-on-write B+ tree.
//! Root publication and free-space reclamation are deliberately separate.

mod cursor;
mod node;
pub use cursor::Cursor;

use calamus_format::{DEFAULT_PAGE_SIZE, HEADER_LEN, Header};
use calamus_io::{MemoryDevice, PageDevice};
use calamus_pager::{Pager, PagerError};
use calamus_types::{Generation, PageId};
use node::{Child, Node, NODE_HEADER, MAX_LEVEL, child_index};
use std::{fmt, sync::{Arc, atomic::{AtomicU64, Ordering}}};

pub type Key = Vec<u8>;
pub type Value = Vec<u8>;
pub type Row = (Key, Value);

#[derive(Debug)]
pub enum TreeError {
    Storage(PagerError),
    Corrupt(&'static str),
    EntryTooLarge,
    AddressExhausted,
    InvalidCheckpoint,
    InvalidPageSize,
}

impl From<PagerError> for TreeError {
    fn from(error: PagerError) -> Self {
        Self::Storage(error)
    }
}

/// Externally managed root metadata, not a crash-safe superblock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    pub root: Option<PageId>,
    pub len: usize,
    pub next_page: PageId,
}

struct Store {
    pager: Pager<Box<dyn PageDevice>>,
    next: AtomicU64,
    capacity: usize,
}

impl Store {
    fn max_entry(&self) -> usize {
        (self.capacity - NODE_HEADER) / 3
    }

    fn read(&self, id: PageId) -> Result<Node, TreeError> {
        if id.0 < 2 || id.0 >= self.next.load(Ordering::Acquire) {
            return Err(TreeError::Corrupt("page outside allocated address range"));
        }
        let (header, bytes) = self.pager.read(id, Generation(id.0))?;
        if header.generation != Generation(id.0) {
            return Err(TreeError::Corrupt("invalid page allocation epoch"));
        }
        Node::decode(header.kind, &bytes, id, self.max_entry())
    }

    fn read_child(&self, child: &Child, level: u16) -> Result<Node, TreeError> {
        let node = self.read(child.id)?;
        if node.level() != level || node.min() != Some(&child.min) {
            return Err(TreeError::Corrupt("child level or separator mismatch"));
        }
        Ok(node)
    }

    fn write(&self, node: Node) -> Result<Child, TreeError> {
        let min = node.min().ok_or(TreeError::Corrupt("empty node"))?.clone();
        let (kind, bytes) = node.encode()?;
        if bytes.len() > self.capacity {
            return Err(TreeError::EntryTooLarge);
        }
        let id = PageId(self.next.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .map_err(|_| TreeError::AddressExhausted)?);
        // IDs are reserved once, even if a write fails. Never overwrite a page.
        self.pager.write_unpublished(Header { kind, id, generation: Generation(id.0) }, &bytes)?;
        Ok(Child { min, id })
    }

    fn pack(&self, mut node: Node) -> Result<Vec<Child>, TreeError> {
        if node.len() == 0 {
            return Ok(Vec::new());
        }
        if node.size() <= self.capacity {
            return Ok(vec![self.write(node)?]);
        }
        let at = node.split_index(self.capacity)?;
        let right = node.split(at);
        Ok(vec![self.write(node)?, self.write(right)?])
    }
}

/// A cheap snapshot is an immutable root ID and an Arc to a shared page store.
/// Each mutation writes only affected nodes and publishes its root on success.
#[derive(Clone)]
pub struct Tree {
    store: Arc<Store>,
    root: Option<PageId>,
    len: usize,
}

impl fmt::Debug for Tree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tree").field("checkpoint", &self.checkpoint()).finish()
    }
}

impl Default for Tree {
    fn default() -> Self {
        Self::new(MemoryDevice::new(DEFAULT_PAGE_SIZE).expect("valid page size"))
            .expect("valid default configuration")
    }
}

impl Tree {
    /// Create on a fresh, exclusively owned device. Pages 0 and 1 are reserved
    /// for future superblocks. Never use this to open an existing tree.
    pub fn new(device: impl PageDevice + 'static) -> Result<Self, TreeError> {
        Self::reopen(device, Checkpoint { root: None, len: 0, next_page: PageId(2) })
    }

    /// Reattach an externally retained root and allocation high-water mark.
    /// The caller must ensure the device is exclusive and next_page exceeds
    /// ALL previously allocated addresses, including abandoned branches.
    /// This is not crash recovery or durable root publication.
    pub fn reopen(device: impl PageDevice + 'static, checkpoint: Checkpoint) -> Result<Self, TreeError> {
        let size = device.page_size();
        if !(128..=65536).contains(&size) {
            return Err(TreeError::InvalidPageSize);
        }
        if checkpoint.next_page.0 < 2
            || checkpoint.root.is_some() != (checkpoint.len != 0)
            || checkpoint.root.is_some_and(|id| id.0 < 2 || id >= checkpoint.next_page) {
            return Err(TreeError::InvalidCheckpoint);
        }
        let store = Arc::new(Store {
            pager: Pager::new(Box::new(device) as Box<dyn PageDevice>)?,
            next: AtomicU64::new(checkpoint.next_page.0),
            capacity: size - HEADER_LEN,
        });
        if let Some(id) = checkpoint.root {
            store.read(id)?;
        }
        Ok(Self { store, root: checkpoint.root, len: checkpoint.len })
    }

    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint { root: self.root, len: self.len, next_page: PageId(self.store.next.load(Ordering::Acquire)) }
    }

    /// Flush pages only; callers must publish root metadata separately.
    pub fn flush(&self) -> Result<(), TreeError> {
        Ok(self.store.pager.flush()?)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, key: &[u8]) -> Result<Option<Value>, TreeError> {
        let Some(id) = self.root else { return Ok(None) };
        let mut node = self.store.read(id)?;
        loop {
            match node {
                Node::Leaf(rows) => return Ok(rows.binary_search_by(|(k, _)| k.as_slice().cmp(key)).ok().map(|i| rows[i].1.clone())),
                Node::Branch { level, children } => {
                    node = self.store.read_child(&children[child_index(&children, key)], level - 1)?;
                }
            }
        }
    }

    /// Conservative inline limits guarantee a two-way byte split for variable
    /// length entries. Overflow records are intentionally not supported yet.
    pub fn insert(&mut self, key: Key, value: Value) -> Result<Option<Value>, TreeError> {
        let max = self.store.max_entry();
        if key.len().checked_add(12).is_none_or(|n| n > max)
            || key.len().checked_add(value.len()).and_then(|n| n.checked_add(8)).is_none_or(|n| n > max) {
            return Err(TreeError::EntryTooLarge);
        }
        let (children, level, old) = match self.root {
            None => (self.store.pack(Node::Leaf(vec![(key, value)]))?, 0, None),
            Some(id) => {
                let node = self.store.read(id)?;
                let level = node.level();
                let (children, old) = self.insert_node(node, key, value)?;
                (children, level, old)
            }
        };
        let len = if old.is_none() { self.len.checked_add(1).ok_or(TreeError::AddressExhausted)? } else { self.len };
        let root = self.finish_root(children, level)?;
        self.root = root;
        self.len = len;
        Ok(old)
    }

    fn insert_node(&self, mut node: Node, key: Key, value: Value) -> Result<(Vec<Child>, Option<Value>), TreeError> {
        let old = match &mut node {
            Node::Leaf(rows) => match rows.binary_search_by(|(k, _)| k.cmp(&key)) {
                Ok(i) => Some(std::mem::replace(&mut rows[i].1, value)),
                Err(i) => { rows.insert(i, (key, value)); None }
            },
            Node::Branch { level, children } => {
                let i = child_index(children, &key);
                let child = self.store.read_child(&children[i], *level - 1)?;
                let (replacement, old) = self.insert_node(child, key, value)?;
                children.splice(i..=i, replacement);
                old
            }
        };
        Ok((self.store.pack(node)?, old))
    }

    pub fn remove(&mut self, key: &[u8]) -> Result<Option<Value>, TreeError> {
        let Some(id) = self.root else { return Ok(None) };
        let node = self.store.read(id)?;
        let level = node.level();
        let Some((children, value)) = self.remove_node(node, key)? else { return Ok(None) };
        let root = self.finish_root(children, level)?;
        let len = self.len.checked_sub(1).ok_or(TreeError::Corrupt("invalid root length"))?;
        self.root = root;
        self.len = len;
        Ok(Some(value))
    }

    fn remove_node(&self, mut node: Node, key: &[u8]) -> Result<Option<(Vec<Child>, Value)>, TreeError> {
        let value = match &mut node {
            Node::Leaf(rows) => {
                let Ok(i) = rows.binary_search_by(|(k, _)| k.as_slice().cmp(key)) else { return Ok(None) };
                rows.remove(i).1
            }
            Node::Branch { level, children } => {
                let i = child_index(children, key);
                let child = self.store.read_child(&children[i], *level - 1)?;
                let Some((replacement, value)) = self.remove_node(child, key)? else { return Ok(None) };
                children.splice(i..=i, replacement);
                if children.len() >= 2 {
                    let left = i.min(children.len() - 2);
                    let mut a = self.store.read_child(&children[left], *level - 1)?;
                    let b = self.store.read_child(&children[left + 1], *level - 1)?;
                    if a.size() < self.store.capacity / 2 || b.size() < self.store.capacity / 2 {
                        a.append(b)?;
                        let merged = self.store.pack(a)?;
                        children.splice(left..=left + 1, merged);
                    }
                }
                value
            }
        };
        Ok(Some((self.store.pack(node)?, value)))
    }

    fn finish_root(&self, mut children: Vec<Child>, level: u16) -> Result<Option<PageId>, TreeError> {
        if children.len() > 1 {
            let level = level.checked_add(1).filter(|&n| n <= MAX_LEVEL).ok_or(TreeError::AddressExhausted)?;
            return Ok(Some(self.store.write(Node::Branch { level, children })?.id));
        }
        let Some(mut root) = children.pop() else { return Ok(None) };
        let mut expected = level;
        loop {
            match self.store.read_child(&root, expected)? {
                Node::Branch { level, mut children } if children.len() == 1 => {
                    root = children.pop().unwrap();
                    expected = level - 1;
                }
                _ => return Ok(Some(root.id)),
            }
        }
    }

    pub fn scan(&self) -> Cursor {
        Cursor::new(self.clone(), None, None)
    }

    /// Inclusive lower bound, no upper bound.
    pub fn scan_from(&self, lower: &[u8]) -> Cursor {
        Cursor::new(self.clone(), Some(lower.to_vec()), None)
    }

    pub fn prefix(&self, prefix: &[u8]) -> Cursor {
        Cursor::new(self.clone(), Some(prefix.to_vec()), Some(prefix.to_vec()))
    }
}

#[cfg(test)]
mod tests;
