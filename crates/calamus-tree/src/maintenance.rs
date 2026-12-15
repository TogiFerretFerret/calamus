//! Read-only diagnostics. Offline open validates durable roots and allocator
//! metadata from the device; the in-process counters are observational.
use crate::{Tree,TreeError,Generation};
use calamus_io::FileDevice;
use calamus_pager::PagerError;
use std::{path::Path,sync::atomic::Ordering};
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct StorageStats{pub records:usize,pub allocated_pages:u64,pub free_pages:u64,pub live_roots:usize,pub cached_pages:usize,pub page_bytes:usize,pub durable_generation:Option<Generation>,pub pager:calamus_pager::PagerStats}
impl Tree{
    pub fn storage_stats(&self)->Result<StorageStats,TreeError>{
        let state=self.store.state.lock().map_err(|_|TreeError::Poisoned)?;
        if state.uncertain{return Err(TreeError::PublicationUncertain)}
        Ok(StorageStats{records:self.len,allocated_pages:self.store.next.load(Ordering::Acquire),free_pages:state.free.available(),live_roots:state.roots.iter().filter(|p|p.strong_count()!=0).count(),cached_pages:self.store.pager.cached_pages()?,page_bytes:self.store.capacity+calamus_format::HEADER_LEN,pager:self.store.pager.stats(),durable_generation:state.durable.as_ref().and_then(|s|s.iter().flatten().map(|b|b.generation).max())})
    }
}
#[doc(hidden)]
pub fn new_backup_device(path:&Path)->Result<FileDevice,TreeError>{Ok(FileDevice::create_new(path,calamus_format::DEFAULT_PAGE_SIZE).map_err(PagerError::Io)?)}
#[doc(hidden)]
pub fn sync_backup_parent(path:&Path)->std::io::Result<()>{FileDevice::sync_parent_directory(path)}
