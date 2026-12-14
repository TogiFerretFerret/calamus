use calamus_alloc::{Extent, ExtentAllocator};
use calamus_types::PageId;
#[test]
fn sparse_address_space_complement() {
    let mut free = ExtentAllocator::from_protected(PageId(2), PageId(1_000_000_000), [PageId(2),PageId(5),PageId(999_999_999)]).unwrap();
    assert_eq!(free.free_extents().collect::<Vec<_>>(), vec![Extent { start: PageId(3), len: 2 }, Extent { start: PageId(6), len: 999_999_993 }]);
    assert_eq!(free.available(), 999_999_995);
    assert_eq!(free.allocate(1).unwrap().start, PageId(3));
}
