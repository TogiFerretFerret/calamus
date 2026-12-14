//! Validated page I/O. Publication, caching and durable allocation are future
//! work. The caller must ensure exclusive ownership of unpublished pages.

use calamus_format::{self as format, Header, PageError};
use calamus_io::PageDevice;
use calamus_types::{Generation, PageId};
use std::io;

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

pub struct Pager<D> {
    device: D,
}

impl<D: PageDevice> Pager<D> {
    pub fn new(device: D) -> Result<Self, PagerError> {
        if device.page_size() < format::HEADER_LEN {
            return Err(PageError::Size.into());
        }
        Ok(Self { device })
    }

    pub fn read(&self, id: PageId, maximum: Generation) -> Result<(Header, Vec<u8>), PagerError> {
        let mut page = vec![0; self.device.page_size()];
        self.device.read_page(id, &mut page)?;
        let (header, payload) = format::decode(&page)?;
        if header.id != id {
            return Err(PagerError::WrongPage { expected: id, actual: header.id });
        }
        if header.generation > maximum {
            return Err(PagerError::FutureGeneration { maximum, actual: header.generation });
        }
        Ok((header, payload.to_vec()))
    }

    /// Does not check allocation ownership or prevent overwriting committed data.
    /// The caller is responsible for providing a fresh unpublished page ID.
    pub fn write_unpublished(&self, header: Header, payload: &[u8]) -> Result<(), PagerError> {
        let mut page = vec![0; self.device.page_size()];
        format::encode(&mut page, header, payload)?;
        self.device.write_page(header.id, &page)?;
        Ok(())
    }

    /// Device flush, not transaction commit or root publication.
    pub fn flush(&self) -> Result<(), PagerError> {
        self.device.flush()?;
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
