//! Page-backed copy-on-write B+ tree with explicit root publication and reclamation.

mod cursor;
mod node;
mod durable;
mod reclaim;
mod metadata;
mod incremental;
mod decoded;
mod recovery;
mod maintenance;
pub use maintenance::{StorageStats,new_backup_device,sync_backup_parent};
pub use incremental::CollectionProgress;
pub use reclaim::ReclaimStats;
pub use cursor::Cursor;

use calamus_alloc::{AllocError, ExtentAllocator};
use calamus_format::{DEFAULT_PAGE_SIZE, HEADER_LEN, Header};
use calamus_io::{MemoryDevice, PageDevice};
use calamus_pager::{Pager, PagerError};
use calamus_types::{Generation, PageId};
use node::{Cell, Child, Node, NODE_HEADER, MAX_LEVEL, MAX_VALUE, OVERFLOW, child_index};
use std::{collections::BTreeSet, fmt, sync::{Arc, Mutex, Weak, atomic::{AtomicU64, Ordering}}};
use durable::Superblock;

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
    Poisoned,
    PublicationUncertain,
    NotDurable,
    InvalidGeneration,
    UnsortedBulkInput,
    NonemptyBulkTarget,
    NoValidSuperblock,
    Allocation(AllocError),
}

impl From<PagerError> for TreeError {
    fn from(error: PagerError) -> Self {
        Self::Storage(error)
    }
}

/// Root metadata. External checkpoints do not pin pages against reclamation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    pub root: Option<PageId>,
    pub len: usize,
    pub next_page: PageId,
    pub next_epoch: Generation,
}

struct RootPin {
    root: Option<PageId>,
    epoch: Generation,
}

struct State {
    next_epoch: Generation,
    free: ExtentAllocator,
    roots: Vec<Weak<RootPin>>,
    durable: Option<[Option<Superblock>; 2]>,
    uncertain: bool,
    collection: Option<incremental::Collection>,
}

struct Store {
    pager: Pager<Box<dyn PageDevice>>,
    decoded: decoded::Cache,
    next: AtomicU64,
    capacity: usize,
    // Serialize physical mutations/publication/reclamation, not snapshot reads.
    gate: Mutex<()>,
    state: Mutex<State>,
}

impl Store {
    fn max_entry(&self) -> usize {
        (self.capacity - NODE_HEADER) / 3
    }

    fn raw(&self, id: PageId) -> Result<(Header, Vec<u8>), TreeError> {
        if id.0 < 2 || id.0 >= self.next.load(Ordering::Acquire) {
            return Err(TreeError::Corrupt("page outside allocated address range"));
        }
        let (header, bytes) = self.pager.read(id, Generation(u64::MAX))?;
        if header.generation.0 == 0 { return Err(TreeError::Corrupt("zero allocation epoch")); }
        Ok((header, bytes))
    }

    fn read_shared(&self,id:PageId)->Result<Arc<Node>,TreeError>{
        // Holding this shard through a miss and write invalidation prevents
        // a reused physical ID from returning a stale parsed node.
        self.decoded.read(id,||{
            let (header,bytes)=self.raw(id)?;
            Node::decode(header.kind,&bytes,id,self.max_entry())
        })
    }
    fn read(&self,id:PageId)->Result<Node,TreeError>{Ok(self.read_shared(id)?.as_ref().clone())}

    fn check_usable(&self) -> Result<(), TreeError> {
        if self.state.lock().map_err(|_| TreeError::Poisoned)?.uncertain {
            return Err(TreeError::PublicationUncertain);
        }
        Ok(())
    }

    fn pin(&self, root: Option<PageId>) -> Result<Arc<RootPin>, TreeError> {
        let mut state = self.state.lock().map_err(|_| TreeError::Poisoned)?;
        let pin = Arc::new(RootPin { root, epoch: state.next_epoch });
        if state.roots.len() >= 256 && state.roots.len().is_multiple_of(64) {
            state.roots.retain(|p| p.strong_count() != 0);
        }
        state.roots.push(Arc::downgrade(&pin));
        Ok(pin)
    }

    fn write_raw(&self, kind: u16, bytes: &[u8]) -> Result<PageId, TreeError> {
        if bytes.len() > self.capacity { return Err(TreeError::EntryTooLarge); }
        let (id, epoch) = {
            let mut state = self.state.lock().map_err(|_| TreeError::Poisoned)?;
            if state.uncertain { return Err(TreeError::PublicationUncertain); }
            let epoch = state.next_epoch;
            state.next_epoch = epoch.next().ok_or(TreeError::AddressExhausted)?;
            let id = if state.collection.is_none() && state.free.available() != 0 {
                state.free.allocate(1).map_err(TreeError::Allocation)?.start
            } else {
                let next = self.next.load(Ordering::Relaxed);
                self.next.store(next.checked_add(1).ok_or(TreeError::AddressExhausted)?, Ordering::Release);
                PageId(next)
            };
            (id, epoch)
        };
        self.decoded.invalidate_and(id,||self.pager.write_unpublished(Header { kind, id, generation: epoch }, bytes).map_err(TreeError::from))?;
        Ok(id)
    }

    fn make_cell(&self, key: &[u8], value: Value) -> Result<Cell, TreeError> {
        let max = self.max_entry();
        if key.len().checked_add(14).is_none_or(|n| n > max) || value.len() > MAX_VALUE {
            return Err(TreeError::EntryTooLarge);
        }
        if key.len() + value.len() + 10 <= max { return Ok(Cell::Inline(value)); }
        if key.len() + 18 > max { return Err(TreeError::EntryTooLarge); }
        let len = value.len();
        let mut next = PageId(0);
        for chunk in value.chunks(self.capacity - 8).rev() {
            let mut payload = next.0.to_le_bytes().to_vec();
            payload.extend_from_slice(chunk);
            next = self.write_raw(OVERFLOW, &payload)?;
        }
        Ok(Cell::Overflow { head: next, len })
    }

    fn walk_overflow(&self, mut id: PageId, mut remaining: usize,
        mut visit: impl FnMut(PageId, &[u8])) -> Result<(), TreeError> {
        if remaining == 0 || remaining > MAX_VALUE { return Err(TreeError::Corrupt("invalid overflow length")); }
        let mut seen = BTreeSet::new();
        while remaining != 0 {
            if !seen.insert(id) { return Err(TreeError::Corrupt("overflow cycle")); }
            let (header, bytes) = self.raw(id)?;
            let count = remaining.min(self.capacity - 8);
            if header.kind != OVERFLOW || bytes.len() != count + 8 {
                return Err(TreeError::Corrupt("invalid overflow page"));
            }
            let next = PageId(u64::from_le_bytes(bytes[..8].try_into().unwrap()));
            visit(id, &bytes[8..]);
            remaining -= count;
            if (remaining == 0) != (next.0 == 0) { return Err(TreeError::Corrupt("invalid overflow termination")); }
            id = next;
        }
        Ok(())
    }

    fn value(&self, cell: &Cell) -> Result<Value, TreeError> {
        match cell {
            Cell::Inline(value) => Ok(value.clone()),
            Cell::Overflow { head, len } => {
                let mut value = Vec::with_capacity(*len);
                self.walk_overflow(*head, *len, |_, chunk| value.extend_from_slice(chunk))?;
                Ok(value)
            }
        }
    }

    fn read_child_shared(&self, child: &Child, level: u16) -> Result<Arc<Node>, TreeError> {
        let node = self.read_shared(child.id)?;
        if node.level() != level || node.min() != Some(&child.min) {
            return Err(TreeError::Corrupt("child level or separator mismatch"));
        }
        Ok(node)
    }
    fn read_child(&self,child:&Child,level:u16)->Result<Node,TreeError>{Ok(self.read_child_shared(child,level)?.as_ref().clone())}

    fn write(&self, node: Node) -> Result<Child, TreeError> {
        let min = node.min().ok_or(TreeError::Corrupt("empty node"))?.clone();
        let (kind, bytes) = node.encode()?;
        if bytes.len() > self.capacity {
            return Err(TreeError::EntryTooLarge);
        }
        let id = self.write_raw(kind, &bytes)?;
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
    _pin: Arc<RootPin>,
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
    /// Create on a fresh, exclusively owned device, without durable publication.
    pub fn new(device: impl PageDevice + 'static) -> Result<Self, TreeError> {
        Self::reopen(device, Checkpoint { root: None, len: 0, next_page: PageId(2), next_epoch: Generation(1) })
    }

    /// External checkpoints require exclusive ownership. They do not survive
    /// reclamation unless a live root handle or superblock protects their pages.
    pub fn reopen(device: impl PageDevice + 'static, checkpoint: Checkpoint) -> Result<Self, TreeError> {
        let size = device.page_size();
        Self::from_parts(Pager::new(Box::new(device) as Box<dyn PageDevice>)?, size, checkpoint, None)
    }

    fn from_parts(pager: Pager<Box<dyn PageDevice>>, size: usize, checkpoint: Checkpoint,
        durable: Option<[Option<Superblock>; 2]>) -> Result<Self, TreeError> {
        if !(128..=65536).contains(&size) { return Err(TreeError::InvalidPageSize); }
        Self::validate_checkpoint(checkpoint)?;
        let store = Arc::new(Store {
            pager,
            decoded: decoded::Cache::new(),
            next: AtomicU64::new(checkpoint.next_page.0),
            capacity: size - HEADER_LEN,
            gate: Mutex::new(()),
            state: Mutex::new(State { next_epoch: checkpoint.next_epoch, free: ExtentAllocator::new(PageId(2), 0).map_err(TreeError::Allocation)?,
                roots: Vec::new(), durable, uncertain: false, collection: None }),
        });
        if let Some(id) = checkpoint.root { store.read(id)?; }
        let pin = store.pin(checkpoint.root)?;
        Ok(Self { store, root: checkpoint.root, len: checkpoint.len, _pin: pin })
    }

    fn validate_checkpoint(checkpoint: Checkpoint) -> Result<(), TreeError> {
        if checkpoint.next_page.0 < 2 || checkpoint.next_epoch.0 == 0
            || checkpoint.root.is_some() != (checkpoint.len != 0)
            || checkpoint.root.is_some_and(|id| id.0 < 2 || id >= checkpoint.next_page) {
            return Err(TreeError::InvalidCheckpoint);
        }
        Ok(())
    }

    pub fn checkpoint(&self) -> Checkpoint {
        let state = self.store.state.lock().unwrap_or_else(|e| e.into_inner());
        Checkpoint { root: self.root, len: self.len, next_page: PageId(self.store.next.load(Ordering::Acquire)), next_epoch: state.next_epoch }
    }

    pub fn ensure_usable(&self) -> Result<(), TreeError> { self.store.check_usable() }

    pub fn clear_cache(&self) -> Result<(), TreeError> { self.store.decoded.clear()?; Ok(self.store.pager.clear_cache()?) }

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
        let mut node = self.store.read_shared(id)?;
        loop {
            match node.as_ref() {
                Node::Leaf(rows) => return rows.binary_search_by(|(k, _)| k.as_slice().cmp(key)).ok().map(|i| self.store.value(&rows[i].1)).transpose(),
                Node::Branch { level, children } => {
                    node = self.store.read_child_shared(&children[child_index(children, key)], *level - 1)?;
                }
            }
        }
    }

    /// Validate the current format's entry limits without allocating pages.
    pub fn validate_entry(&self, key: &[u8], value: &[u8]) -> Result<(), TreeError> {
        let max = self.store.max_entry();
        if key.len().checked_add(14).is_none_or(|n| n > max) || value.len() > MAX_VALUE {
            return Err(TreeError::EntryTooLarge);
        }
        if key.len() + value.len() + 10 > max && key.len() + 18 > max {
            return Err(TreeError::EntryTooLarge);
        }
        Ok(())
    }

    /// Build a fresh tree from strictly increasing keys, filling leaf and
    /// branch pages once rather than copying paths per inserted record.
    /// No root becomes visible on failure. Publication remains explicit.
    pub fn bulk_load_sorted(&mut self,rows:impl IntoIterator<Item=Row>)->Result<(),TreeError>{
        if !self.is_empty(){return Err(TreeError::NonemptyBulkTarget)}
        let store=Arc::clone(&self.store);
        let _gate=store.gate.lock().map_err(|_|TreeError::Poisoned)?;
        store.check_usable()?;
        let mut leaves=Vec::new();let mut node=Node::Leaf(Vec::new());let mut previous=None;let mut len=0usize;
        for (key,value) in rows{
            if previous.as_ref().is_some_and(|p:&Key|p>=&key){return Err(TreeError::UnsortedBulkInput)}
            let cell=store.make_cell(&key,value)?;
            previous=Some(key.clone());
            let Node::Leaf(entries)=&mut node else{unreachable!()};
            entries.push((key,cell));
            if node.size()>store.capacity{
                let right=node.split(node.len()-1);
                leaves.push(store.write(node)?);node=right;
            }
            len=len.checked_add(1).ok_or(TreeError::AddressExhausted)?;
        }
        if node.len()!=0{leaves.push(store.write(node)?);}
        let mut level=0u16;
        while leaves.len()>1{
            level=level.checked_add(1).filter(|&v|v<=MAX_LEVEL).ok_or(TreeError::AddressExhausted)?;
            let mut parents=Vec::new();let mut branch=Node::Branch{level,children:Vec::new()};
            for child in leaves{
                let Node::Branch{children,..}=&mut branch else{unreachable!()};
                children.push(child);
                if branch.size()>store.capacity{
                    let right=branch.split(branch.len()-1);parents.push(store.write(branch)?);branch=right;
                }
            }
            if branch.len()!=0{parents.push(store.write(branch)?);}
            leaves=parents;
        }
        let root=leaves.pop().map(|child|child.id);
        self._pin=store.pin(root)?;self.root=root;self.len=len;Ok(())
    }

    /// Oversized values use immutable overflow chains; keys remain inline.
    pub fn insert(&mut self, key: Key, value: Value) -> Result<Option<Value>, TreeError> {
        let store = Arc::clone(&self.store);
        let _guard = store.gate.lock().map_err(|_| TreeError::Poisoned)?;
        store.check_usable()?;
        let value = store.make_cell(&key, value)?;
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
        self._pin = store.pin(root)?;
        self.root = root;
        self.len = len;
        Ok(old)
    }

    fn insert_node(&self, mut node: Node, key: Key, value: Cell) -> Result<(Vec<Child>, Option<Value>), TreeError> {
        let old = match &mut node {
            Node::Leaf(rows) => match rows.binary_search_by(|(k, _)| k.cmp(&key)) {
                Ok(i) => Some(self.store.value(&std::mem::replace(&mut rows[i].1, value))?),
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
        let store = Arc::clone(&self.store);
        let _guard = store.gate.lock().map_err(|_| TreeError::Poisoned)?;
        store.check_usable()?;
        let Some(id) = self.root else { return Ok(None) };
        let node = self.store.read(id)?;
        let level = node.level();
        let Some((children, value)) = self.remove_node(node, key)? else { return Ok(None) };
        let root = self.finish_root(children, level)?;
        let len = self.len.checked_sub(1).ok_or(TreeError::Corrupt("invalid root length"))?;
        self._pin = store.pin(root)?;
        self.root = root;
        self.len = len;
        Ok(Some(value))
    }

    fn remove_node(&self, mut node: Node, key: &[u8]) -> Result<Option<(Vec<Child>, Value)>, TreeError> {
        let value = match &mut node {
            Node::Leaf(rows) => {
                let Ok(i) = rows.binary_search_by(|(k, _)| k.as_slice().cmp(key)) else { return Ok(None) };
                self.store.value(&rows.remove(i).1)?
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

#[cfg(test)]
mod crash_tests;
