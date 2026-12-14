//! Positional page-device contract and reference implementations.

mod file;
pub use file::FileDevice;

use calamus_types::PageId;
use std::{collections::BTreeMap, io, sync::RwLock};

/// Complete-page I/O. Reads beyond the device end return UnexpectedEof.
/// Sparse file holes may return zero bytes; allocation validity is external.
/// A failed write or flush may have partially succeeded on durable devices.
/// Concurrent access does not imply transaction isolation.
pub trait PageDevice: Send + Sync {
    fn page_size(&self) -> usize;
    fn read_page(&self, id: PageId, out: &mut [u8]) -> io::Result<()>;
    fn write_page(&self, id: PageId, page: &[u8]) -> io::Result<()>;
    fn flush(&self) -> io::Result<()>;
}

impl<T: PageDevice + ?Sized> PageDevice for Box<T> {
    fn page_size(&self) -> usize { (**self).page_size() }
    fn read_page(&self, id: PageId, out: &mut [u8]) -> io::Result<()> { (**self).read_page(id, out) }
    fn write_page(&self, id: PageId, page: &[u8]) -> io::Result<()> { (**self).write_page(id, page) }
    fn flush(&self) -> io::Result<()> { (**self).flush() }
}

/// Sparse, volatile reference device. Flush is a no-op; no crash durability.
pub struct MemoryDevice {
    size: usize,
    pages: RwLock<BTreeMap<PageId, Box<[u8]>>>,
}

impl MemoryDevice {
    pub fn new(page_size: usize) -> io::Result<Self> {
        if page_size == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "zero page size"));
        }
        Ok(Self { size: page_size, pages: RwLock::new(BTreeMap::new()) })
    }

    fn check_size(&self, actual: usize) -> io::Result<()> {
        if actual != self.size {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "incorrect page size"));
        }
        Ok(())
    }
}

impl PageDevice for MemoryDevice {
    fn page_size(&self) -> usize {
        self.size
    }

    fn read_page(&self, id: PageId, out: &mut [u8]) -> io::Result<()> {
        self.check_size(out.len())?;
        let pages = self.pages.read().map_err(|_| io::Error::other("device lock poisoned"))?;
        let page = pages.get(&id).ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "missing page"))?;
        out.copy_from_slice(page);
        Ok(())
    }

    fn write_page(&self, id: PageId, page: &[u8]) -> io::Result<()> {
        self.check_size(page.len())?;
        self.pages.write().map_err(|_| io::Error::other("device lock poisoned"))?
            .insert(id, Box::from(page));
        Ok(())
    }

    fn flush(&self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn sparse_pages_and_errors() {
        let device = MemoryDevice::new(4).unwrap();
        let mut out = [0; 4];
        assert_eq!(device.read_page(PageId(8), &mut out).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        device.write_page(PageId(8), b"abcd").unwrap();
        device.read_page(PageId(8), &mut out).unwrap();
        assert_eq!(&out, b"abcd");
        assert_eq!(device.write_page(PageId(0), b"x").unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn concurrent_disjoint_writes() {
        let device = Arc::new(MemoryDevice::new(1).unwrap());
        std::thread::scope(|scope| {
            for i in 0..16u8 {
                let device = Arc::clone(&device);
                scope.spawn(move || device.write_page(PageId(u64::from(i)), &[i]).unwrap());
            }
        });
        for i in 0..16u8 {
            let mut out = [0];
            device.read_page(PageId(u64::from(i)), &mut out).unwrap();
            assert_eq!(out, [i]);
        }
    }
}
