//! Incremental mark/sweep with a fixed allocation frontier. While a collection
//! is in progress, new writes append beyond that frontier; existing free
//! extents are not reused until the new map is installed.
use crate::{Cell, Node, PageId, Tree, TreeError, node::{LEAF, BRANCH, OVERFLOW}, metadata::{METADATA,Metadata}};
use calamus_alloc::{Extent, ExtentAllocator};
use std::{collections::BTreeSet, sync::atomic::Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CollectionProgress {
    pub work: usize,
    pub complete: bool,
    pub free_pages: u64,
}

enum Task {
    Node(PageId),
    Chain { id: PageId, len: usize, kind: u16 },
}

pub(crate) struct Collection {
    frontier: PageId,
    pending: Vec<Task>,
    marked: BTreeSet<PageId>,
    sweep: Option<ExtentAllocator>,
    cursor: PageId,
}

impl Tree {
    /// Perform at most budget marking tasks or sweep gaps. Root capture,
    /// page decoding and lock acquisition are not hard real-time bounded.
    /// No page IDs below the captured frontier are reused until completion.
    pub fn reclaim_step(&self, budget: usize) -> Result<CollectionProgress, TreeError> {
        let _gate = self.store.gate.lock().map_err(|_| TreeError::Poisoned)?;
        self.ensure_usable()?;
        if budget == 0 {
            let state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
            return Ok(CollectionProgress { work: 0, complete: false, free_pages: state.free.available() });
        }
        let mut cycle = {
            let mut state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
            match state.collection.take() {
                Some(cycle) => cycle,
                None => {
                    let mut pending = Vec::new();
                    state.roots.retain(|p| p.strong_count() != 0);
                    for pin in state.roots.iter().filter_map(|p| p.upgrade()) {
                        if let Some(id) = pin.root { pending.push(Task::Node(id)); }
                    }
                    for block in state.durable.iter().flatten().flatten() {
                        if let Some(id) = block.checkpoint.root { pending.push(Task::Node(id)); }
                        if let Some((id, len)) = block.metadata {
                            pending.push(Task::Chain { id, len, kind: METADATA });
                            let manifest=Metadata::decode(&self.store.read_metadata(id,len)?)?;
                            pending.extend(manifest.segments.into_iter().map(|s|Task::Chain{id:s.head,len:s.len,kind:METADATA}));
                        }
                    }
                    Collection { frontier: PageId(self.store.next.load(Ordering::Acquire)), pending,
                        marked: BTreeSet::new(), sweep: None, cursor: PageId(2) }
                }
            }
        };
        let mut work = 0;
        while work < budget {
            if let Some(task) = cycle.pending.pop() {
                work += 1;
                let id = match &task { Task::Node(id) | Task::Chain { id, .. } => *id };
                if id.0 < 2 || id >= cycle.frontier { return Err(TreeError::Corrupt("collection frontier")); }
                if !cycle.marked.insert(id) { continue; }
                let (header, bytes) = self.store.raw(id)?;
                match task {
                    Task::Node(_) => {
                        if !matches!(header.kind, LEAF | BRANCH) { return Err(TreeError::Corrupt("collection node kind")); }
                        match Node::decode(header.kind, &bytes, id, self.store.max_entry())? {
                            Node::Branch { children, .. } => cycle.pending.extend(children.into_iter().map(|c| Task::Node(c.id))),
                            Node::Leaf(rows) => {
                                for (_, cell) in rows {
                                    if let Cell::Overflow { head, len } = cell {
                                        cycle.pending.push(Task::Chain { id: head, len, kind: OVERFLOW });
                                    }
                                }
                            }
                        }
                    }
                    Task::Chain { len, kind, .. } => {
                        let count = len.min(self.store.capacity - 8);
                        if len == 0 || header.kind != kind || bytes.len() != count + 8 {
                            return Err(TreeError::Corrupt("collection chain page"));
                        }
                        let next = PageId(u64::from_le_bytes(bytes[..8].try_into().unwrap()));
                        let remaining = len - count;
                        if (next.0 == 0) != (remaining == 0) { return Err(TreeError::Corrupt("collection chain termination")); }
                        if remaining != 0 { cycle.pending.push(Task::Chain { id: next, len: remaining, kind }); }
                    }
                }
            } else {
                let free = match &mut cycle.sweep {
                    Some(free) => free,
                    None => cycle.sweep.insert(ExtentAllocator::empty(PageId(2), cycle.frontier).map_err(TreeError::Allocation)?),
                };
                let next = cycle.marked.pop_first();
                let end = next.unwrap_or(cycle.frontier);
                if cycle.cursor < end {
                    free.release(Extent { start: cycle.cursor, len: end.0 - cycle.cursor.0 }).map_err(TreeError::Allocation)?;
                }
                work += 1;
                if next.is_some() {
                    cycle.cursor = PageId(end.0 + 1);
                } else {
                    let mut state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
                    state.free = cycle.sweep.take().expect("sweep exists");
                    return Ok(CollectionProgress { work, complete: true, free_pages: state.free.available() });
                }
            }
        }
        let mut state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
        state.collection = Some(cycle);
        Ok(CollectionProgress { work, complete: false, free_pages: state.free.available() })
    }
}
