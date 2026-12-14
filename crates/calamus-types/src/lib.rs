//! Shared storage identifiers. Page numbers are zero-based.

/// Physical page number; its byte offset depends on the device page size.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PageId(pub u64);

impl PageId {
    /// Returns None for an invalid page size or an overflowing offset.
    pub fn byte_offset(self, page_size: u32) -> Option<u64> {
        if page_size == 0 {
            return None;
        }
        self.0.checked_mul(u64::from(page_size))
    }
}

/// Monotonic publication generation. Never wrap on exhaustion.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Generation(pub u64);

impl Generation {
    pub fn next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_arithmetic() {
        assert_eq!(PageId(3).byte_offset(4096), Some(12288));
        assert_eq!(PageId(u64::MAX).byte_offset(4096), None);
        assert_eq!(PageId(0).byte_offset(0), None);
        assert_eq!(Generation(0).next(), Some(Generation(1)));
        assert_eq!(Generation(u64::MAX).next(), None);
    }
}
