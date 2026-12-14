use super::*;
use calamus_io::MemoryDevice;

#[test]
fn cache_is_bounded_and_reuse_invalidates_old_epoch() {
    let pager = Pager::with_cache(MemoryDevice::new(128).unwrap(), 2).unwrap();
    for id in 2..8 {
        let header = Header { kind: 9, id: PageId(id), generation: Generation(1) };
        pager.write_unpublished(header, &[id as u8]).unwrap();
        assert_eq!(pager.read(header.id, Generation(1)).unwrap().1, vec![id as u8]);
        assert!(pager.cached_pages().unwrap() <= 2);
    }
    let header = Header { kind: 9, id: PageId(7), generation: Generation(2) };
    pager.write_unpublished(header, b"new").unwrap();
    assert!(matches!(pager.read(header.id, Generation(1)), Err(PagerError::FutureGeneration { .. })));
    assert_eq!(pager.read(header.id, Generation(2)).unwrap().1, b"new");
    pager.clear_cache().unwrap();
    assert_eq!(pager.cached_pages().unwrap(), 0);
}

#[test]
fn zero_capacity_disables_cache() {
    let pager = Pager::with_cache(MemoryDevice::new(128).unwrap(), 0).unwrap();
    let header = Header { kind: 9, id: PageId(2), generation: Generation(1) };
    pager.write_unpublished(header, b"data").unwrap();
    assert_eq!(pager.read(header.id, Generation(1)).unwrap().1, b"data");
    assert_eq!(pager.cached_pages().unwrap(), 0);
}
