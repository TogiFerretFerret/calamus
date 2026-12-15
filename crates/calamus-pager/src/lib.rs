//! Validated page I/O with a bounded CLOCK cache.
//! The caller must ensure exclusive ownership of unpublished pages.

use calamus_format::{self as format, Header, PageError};
use calamus_io::PageDevice;
use calamus_types::{Generation, PageId};
use std::{collections::HashMap, io, sync::{Mutex,atomic::{AtomicU64,Ordering}}};

#[derive(Debug)]
pub enum PagerError {
    Io(io::Error),
    Format(PageError),
    WrongPage { expected: PageId, actual: PageId },
    FutureGeneration { maximum: Generation, actual: Generation },
}

impl From<io::Error> for PagerError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<PageError> for PagerError {
    fn from(error: PageError) -> Self {
        Self::Format(error)
    }
}

struct Cached {
    header: Header,
    payload: Vec<u8>,
    used: bool,
}

struct Cache {
    capacity: usize,
    entries: HashMap<PageId, Cached>,
    slots: Vec<PageId>,
    hand: usize,
}

impl Cache {
    fn new(capacity: usize) -> Self {
        Self { capacity, entries: HashMap::new(), slots: Vec::new(), hand: 0 }
    }

    fn invalidate(&mut self, id: PageId) {
        self.entries.remove(&id);
        if let Some(i) = self.slots.iter().position(|&page| page == id) {
            self.slots.swap_remove(i);
            if self.hand >= self.slots.len() { self.hand = 0; }
        }
    }

    fn insert(&mut self, header: Header, payload: Vec<u8>) {
        if self.capacity == 0 { return; }
        self.invalidate(header.id);
        if self.slots.len() == self.capacity {
            loop {
                let id = self.slots[self.hand];
                let entry = self.entries.get_mut(&id).expect("CLOCK slot exists");
                if entry.used {
                    entry.used = false;
                    self.hand = (self.hand + 1) % self.slots.len();
                } else {
                    self.entries.remove(&id);
                    self.slots[self.hand] = header.id;
                    self.hand = (self.hand + 1) % self.slots.len();
                    break;
                }
            }
        } else {
            self.slots.push(header.id);
        }
        self.entries.insert(header.id, Cached { header, payload, used: true });
    }
}

#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct PagerStats{pub hits:u64,pub misses:u64,pub pages_written:u64,pub flushes:u64,pub bytes_read:u64,pub bytes_written:u64}
#[derive(Default)]
struct Counters{hits:AtomicU64,misses:AtomicU64,writes:AtomicU64,flushes:AtomicU64,reads:AtomicU64}
pub struct Pager<D> {
    device: D,
    cache: Vec<Mutex<Cache>>,
    counters:Counters,
}

impl<D: PageDevice> Pager<D> {
    pub fn new(device: D) -> Result<Self, PagerError> {
        Self::with_cache(device, 1024)
    }

    pub fn with_cache(device: D, capacity: usize) -> Result<Self, PagerError> {
        if device.page_size() < format::HEADER_LEN {
            return Err(PageError::Size.into());
        }
        let shards = capacity.clamp(1, 16);
        let cache = (0..shards).map(|i| Mutex::new(Cache::new(capacity / shards + usize::from(i < capacity % shards)))).collect();
        Ok(Self { device, cache,counters:Counters::default() })
    }

    fn shard(&self, id: PageId) -> &Mutex<Cache> { &self.cache[(id.0 % self.cache.len() as u64) as usize] }

    pub fn read(&self, id: PageId, maximum: Generation) -> Result<(Header, Vec<u8>), PagerError> {
        let mut cache = self.shard(id).lock().map_err(|_| io::Error::other("cache poisoned"))?;
        if let Some(entry) = cache.entries.get_mut(&id) {
            if entry.header.generation > maximum {
                return Err(PagerError::FutureGeneration { maximum, actual: entry.header.generation });
            }
            self.counters.hits.fetch_add(1,Ordering::Relaxed);
            entry.used = true;
            return Ok((entry.header, entry.payload.clone()));
        }
        self.counters.misses.fetch_add(1,Ordering::Relaxed);
        let mut page = vec![0; self.device.page_size()];
        self.device.read_page(id, &mut page)?;
        self.counters.reads.fetch_add(1,Ordering::Relaxed);
        let (header, payload) = format::decode(&page)?;
        if header.id != id {
            return Err(PagerError::WrongPage { expected: id, actual: header.id });
        }
        if header.generation > maximum {
            return Err(PagerError::FutureGeneration { maximum, actual: header.generation });
        }
        cache.insert(header, payload.to_vec());
        Ok((header, payload.to_vec()))
    }

    /// Does not check allocation ownership or prevent overwriting committed data.
    /// The caller is responsible for providing a fresh unpublished page ID.
    pub fn write_unpublished(&self, header: Header, payload: &[u8]) -> Result<(), PagerError> {
        let mut page = vec![0; self.device.page_size()];
        format::encode(&mut page, header, payload)?;
        let mut cache = self.shard(header.id).lock().map_err(|_| io::Error::other("cache poisoned"))?;
        cache.invalidate(header.id);
        self.device.write_page(header.id, &page)?;
        self.counters.writes.fetch_add(1,Ordering::Relaxed);
        Ok(())
    }

    pub fn clear_cache(&self) -> Result<(), PagerError> {
        for shard in &self.cache { let mut cache = shard.lock().map_err(|_| io::Error::other("cache poisoned"))?; *cache = Cache::new(cache.capacity); }
        Ok(())
    }

    pub fn cached_pages(&self) -> Result<usize, PagerError> {
        let mut n=0; for shard in &self.cache { n += shard.lock().map_err(|_| io::Error::other("cache poisoned"))?.entries.len(); } Ok(n)
    }

    /// Monotonic process-lifetime page-level counters, not OS/device I/O.
    pub fn stats(&self)->PagerStats{let load=|n:&AtomicU64|n.load(Ordering::Relaxed);let size=self.device.page_size() as u64;let writes=load(&self.counters.writes);PagerStats{hits:load(&self.counters.hits),misses:load(&self.counters.misses),pages_written:writes,flushes:load(&self.counters.flushes),bytes_read:load(&self.counters.reads).saturating_mul(size),bytes_written:writes.saturating_mul(size)}}

    /// Device flush, not transaction commit or root publication.
    pub fn flush(&self) -> Result<(), PagerError> {
        self.device.flush()?;
        self.counters.flushes.fetch_add(1,Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamus_io::MemoryDevice;

    #[test]
    fn roundtrip_and_generation_check() {
        let pager = Pager::new(MemoryDevice::new(4096).unwrap()).unwrap();
        let header = Header { kind: 1, id: PageId(4), generation: Generation(7) };
        pager.write_unpublished(header, b"hello").unwrap();
        assert_eq!(pager.read(PageId(4), Generation(7)).unwrap(), (header, b"hello".to_vec()));
        assert!(matches!(pager.read(PageId(4), Generation(6)), Err(PagerError::FutureGeneration { .. })));
    }

    #[test]
    fn rejects_wrong_physical_page() {
        let device = MemoryDevice::new(64).unwrap();
        let mut bytes = [0; 64];
        format::encode(&mut bytes, Header { kind: 1, id: PageId(5), generation: Generation(1) }, b"x").unwrap();
        device.write_page(PageId(4), &bytes).unwrap();
        let pager = Pager::new(device).unwrap();
        assert!(matches!(pager.read(PageId(4), Generation(1)), Err(PagerError::WrongPage { .. })));
    }
}

#[cfg(test)]
mod cache_tests;
