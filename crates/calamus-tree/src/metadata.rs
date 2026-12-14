//! Checksummed immutable auxiliary metadata chain, rooted by a superblock.
use crate::{PageId, Store, TreeError, durable::Superblock};
use calamus_alloc::Extent;
use calamus_format::Header;
use std::{collections::BTreeSet, sync::atomic::Ordering};

pub(crate) const METADATA: u16 = 24;
#[derive(Clone,Copy)]
pub(crate) struct Segment{pub generation:u64,pub head:PageId,pub len:usize}
pub(crate) struct Metadata {
    pub extents: Vec<Extent>,
    pub feed: Vec<u8>,
    pub segments: Vec<Segment>,
}

impl Metadata {
    pub fn encode(self) -> Result<Vec<u8>, TreeError> {
        let mut out = if self.segments.is_empty(){b"MD01".to_vec()}else{b"MD02".to_vec()};
        out.extend_from_slice(&u32::try_from(self.extents.len()).map_err(|_| TreeError::EntryTooLarge)?.to_le_bytes());
        for e in self.extents {
            out.extend_from_slice(&e.start.0.to_le_bytes());
            out.extend_from_slice(&e.len.to_le_bytes());
        }
        if !self.segments.is_empty(){
            out.extend_from_slice(&(self.segments.len() as u32).to_le_bytes());
            for s in self.segments{out.extend_from_slice(&s.generation.to_le_bytes());out.extend_from_slice(&s.head.0.to_le_bytes());out.extend_from_slice(&(s.len as u64).to_le_bytes());}
        }
        out.extend_from_slice(&self.feed);
        if out.len() > crate::node::MAX_VALUE { return Err(TreeError::EntryTooLarge); }
        Ok(out)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, TreeError> {
        if bytes.len() < 8 || !matches!(&bytes[..4],b"MD01"|b"MD02") { return Err(TreeError::Corrupt("metadata header")); }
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
        let mut tail=&bytes[8+16*count..];let mut segments=Vec::new();
        if &bytes[..4]==b"MD02"{
            if tail.len()<4{return Err(TreeError::Corrupt("segment count"))}
            let count=u32::from_le_bytes(tail[..4].try_into().unwrap()) as usize;tail=&tail[4..];
            if count==0||count>256||count>tail.len()/24{return Err(TreeError::Corrupt("segment count"))}
            let mut previous=None;let mut total=0usize;
            for entry in tail[..count*24].as_chunks::<24>().0{
                let generation=u64::from_le_bytes(entry[..8].try_into().unwrap());
                let head=PageId(u64::from_le_bytes(entry[8..16].try_into().unwrap()));
                let len=usize::try_from(u64::from_le_bytes(entry[16..24].try_into().unwrap())).map_err(|_|TreeError::Corrupt("segment length"))?;
                total=total.checked_add(len).ok_or(TreeError::Corrupt("segment length"))?;
                if head.0<2||len==0||total>crate::node::MAX_VALUE||previous.is_some_and(|p|generation<=p){return Err(TreeError::Corrupt("segment descriptor"))}
                previous=Some(generation);segments.push(Segment{generation,head,len});
            }
            tail=&tail[count*24..];
        }
        Ok(Self { extents, feed:tail.to_vec(),segments })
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
    pub(crate) fn read_feed(&self,metadata:Metadata)->Result<Vec<u8>,TreeError>{
        let mut out=metadata.feed;
        for s in metadata.segments{out.extend(self.read_metadata(s.head,s.len)?);}
        Ok(out)
    }
    pub(crate) fn mark_metadata(&self, block: Superblock, marked: &mut BTreeSet<PageId>) -> Result<(), TreeError> {
        if let Some((head, len)) = block.metadata {
            let manifest=Metadata::decode(&self.read_metadata(head,len)?)?;
            for (head,len) in std::iter::once((head,len)).chain(manifest.segments.iter().map(|s|(s.head,s.len))){
            self.walk_metadata(head, len, |header, _| {
                if header.id >= block.checkpoint.next_page || header.generation >= block.checkpoint.next_epoch {
                    return Err(TreeError::Corrupt("metadata allocation bounds"));
                }
                marked.insert(header.id);
                Ok(())
            })?;
            }
        }
        Ok(())
    }
}
