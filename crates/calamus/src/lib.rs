//! Calamus experimental storage primitives. No database API yet.

pub use calamus_alloc as alloc;
pub use calamus_format as format;
pub use calamus_graph as graph;
pub use calamus_mvcc as mvcc;
pub use calamus_pager as pager;
pub use calamus_io as io;
pub use calamus_key as key;
pub use calamus_types::{Generation, PageId};

#[cfg(test)]
mod tests {
    use super::*;
    use io::PageDevice;

    #[test]
    fn page_device_roundtrip() {
        let device = io::MemoryDevice::new(format::DEFAULT_PAGE_SIZE).unwrap();
        let header = format::Header { kind: 1, id: PageId(4), generation: Generation(1) };
        let mut page = vec![0; device.page_size()];
        let mut key = Vec::new();
        key::push_str(&mut key, "assignment");
        key::push_i64(&mut key, 42);
        format::encode(&mut page, header, &key).unwrap();
        device.write_page(header.id, &page).unwrap();
        page.fill(0);
        device.read_page(header.id, &mut page).unwrap();
        assert_eq!(format::decode(&page), Ok((header, key.as_slice())));
    }
}
