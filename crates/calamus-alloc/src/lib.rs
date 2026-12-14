//! In-memory extent allocator. This is not a persistent free-space map.
//!
//! Callers must independently prove that released pages are unreachable from
//! every active snapshot and recovery-selectable root.

use calamus_types::PageId;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Extent {
    pub start: PageId,
    pub len: u64,
}

impl Extent {
    pub fn end(self) -> Option<PageId> {
        self.start.0.checked_add(self.len).map(PageId)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AllocError {
    Empty,
    OutOfBounds,
    AlreadyFree,
    Exhausted,
}

/// First-fit allocator over a fixed half-open page interval.
pub struct ExtentAllocator {
    start: u64,
    end: u64,
    free: BTreeMap<u64, u64>,
    available: u64,
}

impl ExtentAllocator {
    pub fn new(start: PageId, len: u64) -> Result<Self, AllocError> {
        let end = start.0.checked_add(len).ok_or(AllocError::OutOfBounds)?;
        let mut free = BTreeMap::new();
        if len != 0 {
            free.insert(start.0, end);
        }
        Ok(Self {
            start: start.0,
            end,
            free,
            available: len,
        })
    }

    /// Build the free-space complement of sorted, unique protected page IDs.
    /// Time and memory are proportional to protected pages and free extents,
    /// not to the address-space high-water mark.
    pub fn from_protected(start: PageId, end: PageId, protected: impl IntoIterator<Item = PageId>) -> Result<Self, AllocError> {
        let len = end.0.checked_sub(start.0).ok_or(AllocError::OutOfBounds)?;
        let mut result = Self { start: start.0, end: end.0, free: BTreeMap::new(), available: len };
        let mut cursor = start.0;
        for id in protected {
            if id.0 < cursor || id >= end { return Err(AllocError::OutOfBounds); }
            if cursor < id.0 { result.free.insert(cursor, id.0); }
            cursor = id.0 + 1;
            result.available -= 1;
        }
        if cursor < end.0 { result.free.insert(cursor, end.0); }
        Ok(result)
    }

    /// Empty free map over a bounded address interval.
    pub fn empty(start: PageId, end: PageId) -> Result<Self, AllocError> {
        if end < start { return Err(AllocError::OutOfBounds); }
        Ok(Self { start: start.0, end: end.0, free: BTreeMap::new(), available: 0 })
    }

    pub fn contains_extent(&self, extent: Extent) -> bool {
        extent.len != 0 && extent.end().is_some_and(|end|
            self.free.range(..=extent.start.0).next_back().is_some_and(|(_, &e)| e >= end.0))
    }

    pub fn available(&self) -> u64 {
        self.available
    }

    pub fn allocate(&mut self, len: u64) -> Result<Extent, AllocError> {
        if len == 0 {
            return Err(AllocError::Empty);
        }
        let (start, end) = self
            .free
            .iter()
            .find_map(|(&s, &e)| (e - s >= len).then_some((s, e)))
            .ok_or(AllocError::Exhausted)?;
        self.free.remove(&start);
        if start + len < end {
            self.free.insert(start + len, end);
        }
        self.available -= len;
        Ok(Extent { start: PageId(start), len })
    }

    pub fn release(&mut self, extent: Extent) -> Result<(), AllocError> {
        if extent.len == 0 {
            return Err(AllocError::Empty);
        }
        let mut start = extent.start.0;
        let mut end = extent.end().ok_or(AllocError::OutOfBounds)?.0;
        if start < self.start || end > self.end {
            return Err(AllocError::OutOfBounds);
        }
        let left = self.free.range(..=start).next_back().map(|(&s, &e)| (s, e));
        let right = self.free.range(start..).next().map(|(&s, &e)| (s, e));
        if left.is_some_and(|(_, e)| e > start)
            || right.is_some_and(|(s, _)| s < end)
        {
            return Err(AllocError::AlreadyFree);
        }
        if let Some((s, e)) = left && e == start {
            self.free.remove(&s);
            start = s;
        }
        if let Some((s, e)) = right && s == end {
            self.free.remove(&s);
            end = e;
        }
        self.free.insert(start, end);
        self.available += extent.len;
        Ok(())
    }

    pub fn free_extents(&self) -> impl Iterator<Item = Extent> + '_ {
        self.free.iter().map(|(&start, &end)| Extent {
            start: PageId(start),
            len: end - start,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_both_neighbors() {
        let mut a = ExtentAllocator::new(PageId(2), 10).unwrap();
        let x = a.allocate(2).unwrap();
        let y = a.allocate(3).unwrap();
        let z = a.allocate(2).unwrap();
        a.release(x).unwrap();
        a.release(z).unwrap();
        a.release(y).unwrap();
        assert_eq!(a.available(), 10);
        assert_eq!(a.allocate(10).unwrap(), Extent { start: PageId(2), len: 10 });
    }

    #[test]
    fn rejects_double_free_and_bounds() {
        let mut a = ExtentAllocator::new(PageId(2), 5).unwrap();
        let x = a.allocate(3).unwrap();
        a.release(x).unwrap();
        assert_eq!(a.release(x), Err(AllocError::AlreadyFree));
        assert_eq!(a.release(Extent { start: PageId(0), len: 1 }), Err(AllocError::OutOfBounds));
        assert_eq!(a.allocate(6), Err(AllocError::Exhausted));
        assert_eq!(a.allocate(0), Err(AllocError::Empty));
    }

    #[test]
    fn differential_single_pages() {
        let mut a = ExtentAllocator::new(PageId(0), 64).unwrap();
        let mut used = [false; 64];
        let mut rng = 123u64;
        for _ in 0..4000 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let i = ((rng >> 32) % 64) as usize;
            if used[i] {
                a.release(Extent { start: PageId(i as u64), len: 1 }).unwrap();
                used[i] = false;
            } else if let Some(j) = used.iter().position(|&v| !v) {
                assert_eq!(a.allocate(1).unwrap().start, PageId(j as u64));
                used[j] = true;
            }
            assert_eq!(a.available(), used.iter().filter(|&&v| !v).count() as u64);
        }
    }
}
