use crate::{Cell, Checkpoint, Generation, Key, Node, PageId, Store, Tree, TreeError};
use calamus_alloc::ExtentAllocator;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReclaimStats {
    pub live_roots: usize,
    pub oldest_pin_epoch: Option<Generation>,
    pub protected_pages: usize,
    pub newly_free_pages: usize,
    pub free_pages: usize,
    pub free_extents: usize,
}

type Bounds = (Key, Key, usize);

impl Store {
    // Validate reachable nodes and overflow chains. A level decrease prevents
    // branch cycles; the per-root set also rejects duplicate node references.
    fn mark_node(&self, id: PageId, node: Node, visited: &mut BTreeSet<PageId>,
        marked: &mut BTreeSet<PageId>) -> Result<Bounds, TreeError> {
        if !visited.insert(id) { return Err(TreeError::Corrupt("duplicate node reference")); }
        marked.insert(id);
        match node {
            Node::Leaf(rows) => {
                for (_, cell) in &rows {
                    if let Cell::Overflow { head, len } = cell {
                        self.walk_overflow(*head, *len, |page, _| { marked.insert(page); })?;
                    }
                }
                let min = rows.first().ok_or(TreeError::Corrupt("empty leaf"))?.0.clone();
                let max = rows.last().unwrap().0.clone();
                Ok((min, max, rows.len()))
            }
            Node::Branch { level, children } => {
                let mut min = None;
                let mut max: Option<Key> = None;
                let mut count = 0usize;
                for child in children {
                    let node = self.read_child(&child, level - 1)?;
                    let (lo, hi, n) = self.mark_node(child.id, node, visited, marked)?;
                    if max.as_ref().is_some_and(|previous| previous >= &lo) {
                        return Err(TreeError::Corrupt("overlapping child ranges"));
                    }
                    if min.is_none() { min = Some(lo); }
                    max = Some(hi);
                    count = count.checked_add(n).ok_or(TreeError::AddressExhausted)?;
                }
                Ok((min.ok_or(TreeError::Corrupt("empty branch"))?, max.unwrap(), count))
            }
        }
    }

    pub(crate) fn mark_root(&self, root: Option<PageId>, marked: &mut BTreeSet<PageId>) -> Result<usize, TreeError> {
        let Some(id) = root else { return Ok(0) };
        let node = self.read(id)?;
        Ok(self.mark_node(id, node, &mut BTreeSet::new(), marked)?.2)
    }
    pub(crate) fn mark_checkpoint(&self, checkpoint: Checkpoint, marked: &mut BTreeSet<PageId>) -> Result<(), TreeError> {
        let mut pages = BTreeSet::new();
        if self.mark_root(checkpoint.root, &mut pages)? != checkpoint.len {
            return Err(TreeError::Corrupt("superblock count mismatch"));
        }
        for &id in &pages {
            if id >= checkpoint.next_page || self.raw(id)?.0.generation >= checkpoint.next_epoch {
                return Err(TreeError::Corrupt("page exceeds checkpoint allocation bounds"));
            }
        }
        marked.extend(pages);
        Ok(())
    }
}

impl Tree {
    /// Conservative, explicit mark-and-sweep. All live root handles (including
    /// transactions and cursors) and both valid superblocks protect their pages.
    /// Page mutations and publication are excluded during collection.
    ///
    /// External checkpoint copies are NOT pins. A failed validation leaves
    /// the previous free set untouched. Allocation may reuse only swept IDs.
    pub fn reclaim(&self) -> Result<ReclaimStats, TreeError> {
        let _gate = self.store.gate.lock().map_err(|_| TreeError::Poisoned)?;
        self.ensure_usable()?;
        let (pins, durable_roots) = {
            let mut state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
            let pins: Vec<_> = state.roots.iter().filter_map(|p| p.upgrade()).collect();
            state.roots.retain(|p| p.strong_count() != 0);
            state.collection = None;
            let durable_roots: Vec<_> = state.durable.iter().flatten().flatten().copied().collect();
            (pins, durable_roots)
        };
        let mut roots = BTreeSet::new();
        let mut marked = BTreeSet::new();
        for pin in &pins {
            if roots.insert(pin.root) { self.store.mark_root(pin.root, &mut marked)?; }
        }
        for superblock in durable_roots {
            // Validate the durable count even when another pin shares the root.
            self.store.mark_checkpoint(superblock.checkpoint, &mut marked)?;
            self.store.mark_metadata(superblock, &mut marked)?;
        }
        let high_water = self.store.next.load(std::sync::atomic::Ordering::Acquire);
        let free = ExtentAllocator::from_protected(PageId(2), PageId(high_water), marked.iter().copied()).map_err(TreeError::Allocation)?;
        let mut state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
        // Previously free extents cannot become live without allocation removing them.
        let newly_free_pages = usize::try_from(free.available().checked_sub(state.free.available()).ok_or(TreeError::Corrupt("free extent overlaps live page"))?).map_err(|_| TreeError::AddressExhausted)?;
        let stats = ReclaimStats {
            live_roots: pins.len(),
            oldest_pin_epoch: pins.iter().map(|p| p.epoch).min(),
            protected_pages: marked.len(),
            newly_free_pages,
            free_pages: usize::try_from(free.available()).map_err(|_| TreeError::AddressExhausted)?,
            free_extents: free.free_extents().count(),
        };
        state.free = free;
        Ok(stats)
    }
}
