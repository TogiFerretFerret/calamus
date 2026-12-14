//! Checksummed immutable auxiliary metadata chain, rooted by a superblock.
use crate::{PageId, Store, TreeError, durable::Superblock};
use calamus_alloc::Extent;
use calamus_format::Header;
use std::{collections::BTreeSet, sync::atomic::Ordering};

pub(crate) const METADATA: u16 = 24;
pub(crate) struct Metadata {
    pub extents: Vec<Extent>,
    pub feed: Vec<u8>,
}

impl Metadata {
    pub fn encode(self) -> Result<Vec<u8>, TreeError> {
        let mut out = b"MD01".to_vec();
        out.extend_from_slice(&u32::try_from(self.extents.len()).map_err(|_| TreeError::EntryTooLarge)?.to_le_bytes());
        for e in self.extents {
            out.extend_from_slice(&e.start.0.to_le_bytes());
            out.extend_from_slice(&e.len.to_le_bytes());
        }
        out.extend_from_slice(&self.feed);
        if out.len() > crate::node::MAX_VALUE { return Err(TreeError::EntryTooLarge); }
        Ok(out)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, TreeError> {
        if bytes.len() < 8 || &bytes[..4] != b"MD01" { return Err(TreeError::Corrupt("metadata header")); }
        let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        if count > 65536 || count > (bytes.len()-8)/16 { return Err(TreeError::Corrupt("metadata extent count")); }
        let mut extents = Vec::with_capacity(count);
        let mut end = PageId(2);
        for entry in bytes[8..8+16*count].as_chunks::<16>().0.iter() {
            let extent = Extent { start: PageId(u64::from_le_bytes(entry[..8].try_into().unwrap())), len: u64::from_le_bytes(entry[8..].try_into().unwrap()) };
            if extent.start < end || extent.len == 0 { return Err(TreeError::Corrupt("metadata extent order")); }
            end = extent.end().ok_or(TreeError::Corrupt("metadata extent overflow"))?;
            extents.push(extent);
        }
        Ok(Self { extents, feed: bytes[8+16*count..].to_vec() })
    }
}
impl Store {
    pub(crate) fn write_metadata(&self, bytes: &[u8]) -> Result<PageId, TreeError> {
        let mut next = PageId(0);
        for chunk in bytes.chunks(self.capacity - 8).rev() {
            let (id, epoch) = {
                let mut state = self.state.lock().map_err(|_| TreeError::Poisoned)?;
                let id = self.next.load(Ordering::Relaxed);
                let epoch = state.next_epoch;
                state.next_epoch = epoch.next().ok_or(TreeError::AddressExhausted)?;
                self.next.store(id.checked_add(1).ok_or(TreeError::AddressExhausted)?, Ordering::Release);
                (PageId(id), epoch)
            };
            let mut payload = next.0.to_le_bytes().to_vec();
            payload.extend_from_slice(chunk);
            self.pager.write_unpublished(Header { kind: METADATA, id, generation: epoch }, &payload)?;
            next = id;
        }
        Ok(next)
    }
    fn walk_metadata(&self, mut id: PageId, mut len: usize, mut visit: impl FnMut(Header, &[u8]) -> Result<(), TreeError>) -> Result<(), TreeError> {
        let mut seen = BTreeSet::new();
        while len > 0 {
            if !seen.insert(id) { return Err(TreeError::Corrupt("metadata cycle")); }
            let (header, bytes) = self.raw(id)?;
            let count = len.min(self.capacity - 8);
            if header.kind != METADATA || bytes.len() != count + 8 { return Err(TreeError::Corrupt("metadata page")); }
            visit(header, &bytes[8..])?;
            len -= count;
            id = PageId(u64::from_le_bytes(bytes[..8].try_into().unwrap()));
            if (id.0 == 0) != (len == 0) { return Err(TreeError::Corrupt("metadata termination")); }
        }
        Ok(())
    }
    pub(crate) fn read_metadata(&self, head: PageId, len: usize) -> Result<Vec<u8>, TreeError> {
        let mut bytes = Vec::with_capacity(len);
        self.walk_metadata(head, len, |_, chunk| { bytes.extend_from_slice(chunk); Ok(()) })?;
        Ok(bytes)
    }
    pub(crate) fn mark_metadata(&self, block: Superblock, marked: &mut BTreeSet<PageId>) -> Result<(), TreeError> {
        if let Some((head, len)) = block.metadata {
            self.walk_metadata(head, len, |header, _| {
                if header.id >= block.checkpoint.next_page || header.generation >= block.checkpoint.next_epoch {
                    return Err(TreeError::Corrupt("metadata allocation bounds"));
                }
                marked.insert(header.id);
                Ok(())
            })?;
        }
        Ok(())
    }
}
