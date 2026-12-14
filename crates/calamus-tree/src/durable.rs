//! Alternating checksummed superblocks. Acknowledgement follows the second
//! flush. An ambiguous failure freezes mutation/reclamation until reopen.

use crate::{Checkpoint, Generation, PageId, Tree, TreeError, metadata::{Metadata,Segment}};
use calamus_format::{Header, DEFAULT_PAGE_SIZE};
use calamus_io::{FileDevice, PageDevice};
use calamus_pager::{Pager, PagerError};
use std::{collections::{BTreeMap,BTreeSet}, io, path::Path};

const KIND: u16 = 23;
const MAGIC: &[u8; 4] = b"SB02";
const PAYLOAD: usize = 56;

#[derive(Clone, Copy)]
pub(crate) struct Superblock {
    pub generation: Generation,
    pub checkpoint: Checkpoint,
    pub slot: u64,
    pub metadata: Option<(PageId, usize)>,
}

impl Superblock {
    fn encode(self) -> Result<Vec<u8>, TreeError> {
        let mut bytes = Vec::with_capacity(PAYLOAD);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(self.slot as u32).to_le_bytes());
        bytes.extend_from_slice(&self.checkpoint.root.map_or(0, |p| p.0).to_le_bytes());
        let count = u64::try_from(self.checkpoint.len).map_err(|_| TreeError::AddressExhausted)?;
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&self.checkpoint.next_page.0.to_le_bytes());
        bytes.extend_from_slice(&self.checkpoint.next_epoch.0.to_le_bytes());
        let (head, len) = self.metadata.unwrap_or((PageId(0), 0));
        bytes.extend_from_slice(&head.0.to_le_bytes());
        bytes.extend_from_slice(&(len as u64).to_le_bytes());
        Ok(bytes)
    }

    fn decode(header: Header, bytes: &[u8]) -> Result<Self, TreeError> {
        if header.kind != KIND || bytes.len() != PAYLOAD || &bytes[..4] != MAGIC
            || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as u64 != header.id.0 || header.id.0 > 1 {
            return Err(TreeError::InvalidCheckpoint);
        }
        let get = |start: usize| u64::from_le_bytes(bytes[start..start + 8].try_into().unwrap());
        let root = get(8);
        let checkpoint = Checkpoint {
            root: (root != 0).then_some(PageId(root)),
            len: usize::try_from(get(16)).map_err(|_| TreeError::InvalidCheckpoint)?,
            next_page: PageId(get(24)),
            next_epoch: Generation(get(32)),
        };
        Tree::validate_checkpoint(checkpoint)?;
        let head = PageId(get(40));
        let len = usize::try_from(get(48)).map_err(|_| TreeError::InvalidCheckpoint)?;
        if (head.0 == 0) != (len == 0) || len > crate::node::MAX_VALUE || (head.0 != 0 && (head.0 < 2 || head >= checkpoint.next_page)) {
            return Err(TreeError::InvalidCheckpoint);
        }
        Ok(Self { generation: header.generation, checkpoint, slot: header.id.0, metadata: (len != 0).then_some((head, len)) })
    }

    fn read(pager: &Pager<Box<dyn PageDevice>>, slot: u64) -> Result<Option<Self>, TreeError> {
        match pager.read(PageId(slot), Generation(u64::MAX)) {
            Ok((header, bytes)) => Ok(Self::decode(header, &bytes).ok()),
            Err(PagerError::Io(error)) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(PagerError::Format(_) | PagerError::WrongPage { .. }) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write(self, pager: &Pager<Box<dyn PageDevice>>) -> Result<(), TreeError> {
        let id = PageId(self.slot);
        pager.write_unpublished(Header { kind: KIND, id, generation: self.generation }, &self.encode()?)?;
        Ok(())
    }
}

impl Tree {
    /// Initialize durable metadata on a fresh, exclusively owned device.
    /// The device's flush implementation must provide stable storage for
    /// crash durability; MemoryDevice is useful for tests but remains volatile.
    pub fn create_durable(device: impl PageDevice + 'static) -> Result<Self, TreeError> {
        let tree = Self::new(device)?;
        let initial = Superblock { generation: Generation(0), checkpoint: tree.checkpoint(), slot: 0, metadata: None };
        tree.store.pager.flush()?;
        initial.write(&tree.store.pager)?;
        tree.store.pager.flush()?;
        tree.store.state.lock().map_err(|_| TreeError::Poisoned)?.durable = Some([Some(initial), None]);
        Ok(tree)
    }

    /// Recover the newest valid metadata slot, then validate its reachable
    /// tree and the fallback tree. Bad metadata may be ignored; a valid
    /// superblock pointing to corrupt data is a hard error, not silent rollback.
    pub fn recover(device: impl PageDevice + 'static) -> Result<Self, TreeError> {
        let size = device.page_size();
        let pager = Pager::new(Box::new(device) as Box<dyn PageDevice>)?;
        let slots = [Superblock::read(&pager, 0)?, Superblock::read(&pager, 1)?];
        let latest = slots.iter().flatten().max_by_key(|s| s.generation).copied()
            .ok_or(TreeError::NoValidSuperblock)?;
        for s in slots.iter().flatten() {
            if s.checkpoint.next_page > latest.checkpoint.next_page
                || s.checkpoint.next_epoch > latest.checkpoint.next_epoch {
                return Err(TreeError::InvalidCheckpoint);
            }
        }
        let tree = Self::from_parts(pager, size, latest.checkpoint, Some(slots))?;
        let mut validated=BTreeMap::new();let mut marked=BTreeSet::new();let mut latest_extents=Vec::new();
        for s in slots.iter().flatten(){
            tree.store.validate_recovery_root(s.checkpoint,&mut validated,&mut marked)?;
            tree.store.mark_metadata(*s,&mut marked)?;
            if let Some((head,len))=s.metadata{
                let metadata=Metadata::decode(&tree.store.read_metadata(head,len)?)?;
                if s.slot==latest.slot{latest_extents=metadata.extents;}
            }
        }
        // Both roots were validated above; reuse that traversal, not the
        // persisted hints, to derive the allocator map.
        let free=calamus_alloc::ExtentAllocator::from_protected(PageId(2),latest.checkpoint.next_page,marked).map_err(TreeError::Allocation)?;
        for extent in latest_extents{
            if !free.contains_extent(extent){return Err(TreeError::Corrupt("persisted free extent overlaps protected pages"))}
        }
        tree.store.state.lock().map_err(|_|TreeError::Poisoned)?.free=free;
        Ok(tree)
    }

    /// Create a fresh file (fails if the path already exists).
    pub fn create_file(path: impl AsRef<Path>) -> Result<Self, TreeError> {
        Self::create_file_with_namespace_status(path).map(|(tree, _)| tree)
    }

    /// Return whether the parent-directory flush request succeeded. On Windows
    /// write-through creation is also requested, but a successful directory
    /// flush is not a portable proof of namespace durability.
    pub fn create_file_with_namespace_status(path: impl AsRef<Path>) -> Result<(Self, bool), TreeError> {
        let device = FileDevice::create_new(path.as_ref(), DEFAULT_PAGE_SIZE)
            .map_err(PagerError::Io)?;
        let tree = Self::create_durable(device)?;
        let sync = FileDevice::sync_parent_directory(path);
        #[cfg(unix)]
        if let Err(error) = sync { return Err(PagerError::Io(error).into()); }
        #[cfg(unix)]
        let synced = true;
        #[cfg(not(unix))]
        let synced = sync.is_ok();
        Ok((tree, synced))
    }

    /// Open an existing file using the default page size.
    pub fn open_file(path: impl AsRef<Path>) -> Result<Self, TreeError> {
        let device = FileDevice::open_existing(path, DEFAULT_PAGE_SIZE)
            .map_err(PagerError::Io)?;
        Self::recover(device)
    }

    pub fn durable_generation(&self) -> Result<Option<Generation>, TreeError> {
        let state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
        if state.uncertain { return Err(TreeError::PublicationUncertain); }
        Ok(state.durable.as_ref().and_then(|slots| slots.iter().flatten().map(|s| s.generation).max()))
    }

    /// Return the committed opaque change-feed payload.
    pub fn durable_feed(&self) -> Result<Vec<u8>, TreeError> {
        let _gate = self.store.gate.lock().map_err(|_| TreeError::Poisoned)?;
        self.ensure_usable()?;
        let metadata = {
            let state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
            state.durable.as_ref().and_then(|slots| slots.iter().flatten().max_by_key(|s| s.generation)).and_then(|s| s.metadata)
        };
        match metadata {
            Some((head, len)) => self.store.read_feed(Metadata::decode(&self.store.read_metadata(head, len)?)?),
            None => Ok(Vec::new()),
        }
    }

    /// Publish this root at the next logical generation. Only the alternate
    /// slot is overwritten, and the previous valid slot remains a recovery root.
    pub fn publish(&self, generation: Generation) -> Result<(), TreeError> {
        self.publish_batch(generation, generation, &[])
    }

    /// Publish a contiguous group of logical commits with one physical flush pair.
    /// Metadata is opaque to the tree except for the checked allocator envelope.
    pub fn publish_batch(&self, first: Generation, generation: Generation, feed: &[u8]) -> Result<(), TreeError> {
        self.publish_feed_segments(first,generation,feed,&[])
    }

    /// Publish a feed prefix and ordered immutable logical segments. Existing
    /// segments are reused only if their exact contents match.
    pub fn publish_feed_segments(&self,first:Generation,generation:Generation,feed:&[u8],parts:&[(u64,Vec<u8>)])->Result<(),TreeError>{
        let _gate = self.store.gate.lock().map_err(|_| TreeError::Poisoned)?;
        self.ensure_usable()?;
        let previous = {
            let state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
            state.durable.as_ref().and_then(|slots| slots.iter().flatten().max_by_key(|s| s.generation)).copied().ok_or(TreeError::NotDurable)?
        };
        if previous.generation.next() != Some(first) || generation < first { return Err(TreeError::InvalidGeneration); }
        // Reserve metadata pages before capturing the persisted free extents:
        // metadata pages use append-only allocation, so no advertised free
        // extent can include the metadata chain itself.
        let extents = {
            let state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
            state.free.free_extents().take(65536).collect()
        };
        let mut segments=Vec::new();
        if !parts.is_empty(){
            if parts.len()>256{return Err(TreeError::EntryTooLarge)}
            let old=if let Some((head,len))=previous.metadata{Metadata::decode(&self.store.read_metadata(head,len)?)?.segments}else{Vec::new()};
            let mut total=feed.len();let mut last=None;
            for (g,bytes) in parts{
                total=total.checked_add(bytes.len()).ok_or(TreeError::EntryTooLarge)?;
                if bytes.is_empty()||total>crate::node::MAX_VALUE||last.is_some_and(|n|*g<=n){return Err(TreeError::EntryTooLarge)}
                last=Some(*g);
                let reuse=old.binary_search_by_key(g,|s|s.generation).ok().map(|i|old[i]);
                let segment=if let Some(s)=reuse && s.len==bytes.len() && self.store.read_metadata(s.head,s.len)?==*bytes{s}
                    else{Segment{generation:*g,head:self.store.write_metadata(bytes)?,len:bytes.len()}};
                segments.push(segment);
            }
        }
        let bytes = Metadata { extents, feed: feed.to_vec(),segments }.encode()?;
        let metadata = Some((self.store.write_metadata(&bytes)?, bytes.len()));
        let next = Superblock { generation, checkpoint: self.checkpoint(), slot: 1 - previous.slot, metadata };
        let result = (|| {
            self.store.pager.flush()?;
            next.write(&self.store.pager)?;
            self.store.pager.flush()?;
            Ok::<(), TreeError>(())
        })();
        let mut state = self.store.state.lock().map_err(|_| TreeError::Poisoned)?;
        if result.is_err() {
            state.uncertain = true;
            return Err(TreeError::PublicationUncertain);
        }
        state.durable.as_mut().expect("durable store")[next.slot as usize] = Some(next);
        Ok(())
    }
}
