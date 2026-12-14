use super::*;
use calamus_io::FileDevice;
use std::{collections::BTreeMap, io, sync::atomic::{AtomicBool, Ordering}};

fn small_tree() -> Tree {
    Tree::new(MemoryDevice::new(128).unwrap()).unwrap()
}

fn rows(tree: &Tree) -> Vec<Row> {
    tree.scan().collect::<Result<Vec<_>, _>>().unwrap()
}

/// Validate uniform leaf depth, exact separator minima and disjoint ranges.
fn check_node(tree: &Tree, id: PageId, level: u16) -> (Key, Key, usize) {
    let node = tree.store.read(id).unwrap();
    assert_eq!(node.level(), level);
    assert!(node.size() <= tree.store.capacity);
    match node {
        Node::Leaf(entries) => (entries.first().unwrap().0.clone(), entries.last().unwrap().0.clone(), entries.len()),
        Node::Branch { children, .. } => {
            let mut first = None;
            let mut last: Option<Key> = None;
            let mut count = 0;
            for child in children {
                let (min, max, n) = check_node(tree, child.id, level - 1);
                assert_eq!(child.min, min);
                if let Some(previous) = &last {
                    assert!(previous < &min);
                }
                if first.is_none() { first = Some(min); }
                last = Some(max);
                count += n;
            }
            (first.unwrap(), last.unwrap(), count)
        }
    }
}

fn check(tree: &Tree) {
    if let Some(root) = tree.root {
        let level = tree.store.read(root).unwrap().level();
        if let Node::Branch { children, .. } = tree.store.read(root).unwrap() {
            assert!(children.len() >= 2);
        }
        assert_eq!(check_node(tree, root, level).2, tree.len());
    } else {
        assert!(tree.is_empty());
    }
}

#[test]
fn multi_level_splits_merges_and_root_collapse() {
    let mut tree = small_tree();
    for i in (0..300u32).rev() {
        tree.insert(i.to_be_bytes().to_vec(), vec![7; 9]).unwrap();
    }
    let root = tree.root.unwrap();
    assert!(tree.store.read(root).unwrap().level() >= 2);
    check(&tree);
    let old = tree.clone();
    let cursor = old.scan_from(&100u32.to_be_bytes());
    for i in 0..300u32 {
        assert_eq!(tree.remove(&i.to_be_bytes()).unwrap(), Some(vec![7; 9]));
        if i % 17 == 0 { check(&tree); }
    }
    assert!(tree.is_empty());
    assert_eq!(tree.root, None);
    assert_eq!(old.len(), 300);
    assert_eq!(old.get(&150u32.to_be_bytes()).unwrap(), Some(vec![7; 9]));
    assert_eq!(cursor.collect::<Result<Vec<_>, _>>().unwrap().len(), 200);
    check(&old);
}

#[test]
fn path_copy_does_not_rewrite_unaffected_subtrees() {
    let mut tree = small_tree();
    for i in 0..200u32 {
        tree.insert(i.to_be_bytes().to_vec(), vec![1; 8]).unwrap();
    }
    let before = tree.clone();
    let old_root = tree.root.unwrap();
    let height = tree.store.read(old_root).unwrap().level();
    let Node::Branch { children: left, .. } = tree.store.read(old_root).unwrap() else { panic!("expected branch") };
    let high_water = tree.checkpoint().next_page.0;
    assert_eq!(tree.insert(0u32.to_be_bytes().to_vec(), vec![2; 8]).unwrap(), Some(vec![1; 8]));
    let Node::Branch { children: right, .. } = tree.store.read(tree.root.unwrap()).unwrap() else { panic!("expected branch") };
    assert_ne!(left[0].id, right[0].id);
    assert_eq!(left[1..].iter().map(|c| c.id).collect::<Vec<_>>(), right[1..].iter().map(|c| c.id).collect::<Vec<_>>());
    assert_eq!(tree.checkpoint().next_page.0 - high_water, u64::from(height) + 1);
    assert_eq!(before.get(&0u32.to_be_bytes()).unwrap(), Some(vec![1; 8]));
    assert_eq!(tree.get(&0u32.to_be_bytes()).unwrap(), Some(vec![2; 8]));
}

#[test]
fn differential_variable_length_updates() {
    let mut tree = small_tree();
    let mut map = BTreeMap::new();
    let mut rng = 1234567u64;
    for step in 0..3000 {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        let n = ((rng >> 32) % 140) as u16;
        let mut key = n.to_be_bytes().to_vec();
        key.extend(std::iter::repeat_n(0x80, (n % 9) as usize));
        if rng & 3 == 0 {
            assert_eq!(tree.remove(&key).unwrap(), map.remove(&key));
        } else {
            let value = vec![n as u8; ((rng >> 16) % 10) as usize];
            assert_eq!(tree.insert(key.clone(), value.clone()).unwrap(), map.insert(key.clone(), value));
        }
        assert_eq!(tree.get(&key).unwrap().as_ref(), map.get(&key));
        assert_eq!(tree.len(), map.len());
        if step % 43 == 0 {
            check(&tree);
            assert_eq!(rows(&tree), map.clone().into_iter().collect::<Vec<_>>());
        }
    }
    check(&tree);
    assert_eq!(rows(&tree), map.into_iter().collect::<Vec<_>>());
}

#[test]
fn prefix_empty_keys_and_oversized_entries() {
    let mut tree = small_tree();
    for key in [b"".as_slice(), b"a", b"aa", b"ab", b"b", b"\xff", b"\xff\xff"] {
        tree.insert(key.to_vec(), vec![]).unwrap();
    }
    assert_eq!(tree.prefix(b"a").collect::<Result<Vec<_>, _>>().unwrap().len(), 3);
    assert_eq!(tree.prefix(b"\xff").collect::<Result<Vec<_>, _>>().unwrap().len(), 2);
    assert_eq!(tree.prefix(b"").collect::<Result<Vec<_>, _>>().unwrap().len(), 7);
    assert_eq!(tree.prefix(b"ax").collect::<Result<Vec<_>, _>>().unwrap().len(), 0);
    assert_eq!(tree.get(b"").unwrap(), Some(vec![]));
    let checkpoint = tree.checkpoint();
    assert!(matches!(tree.insert(vec![0; 100], vec![]), Err(TreeError::EntryTooLarge)));
    assert_eq!(tree.checkpoint(), checkpoint);
}

#[test]
fn reopen_file_backed_tree_and_append() {
    let path = std::env::temp_dir().join(format!("calamus-tree-{}-{}.db", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let checkpoint;
    {
        let mut tree = Tree::new(FileDevice::open(&path, 256).unwrap()).unwrap();
        for i in 0..100u32 {
            tree.insert(i.to_be_bytes().to_vec(), vec![i as u8; 12]).unwrap();
        }
        tree.flush().unwrap();
        checkpoint = tree.checkpoint();
    }
    {
        let mut tree = Tree::reopen(FileDevice::open(&path, 256).unwrap(), checkpoint).unwrap();
        assert_eq!(tree.len(), 100);
        assert_eq!(tree.get(&57u32.to_be_bytes()).unwrap(), Some(vec![57; 12]));
        check(&tree);
        let old = tree.clone();
        tree.insert(57u32.to_be_bytes().to_vec(), vec![9]).unwrap();
        assert_eq!(old.get(&57u32.to_be_bytes()).unwrap(), Some(vec![57; 12]));
        assert!(tree.root.unwrap() >= checkpoint.next_page);
        tree.flush().unwrap();
    }
    std::fs::remove_file(path).unwrap();
}

struct FaultDevice {
    inner: MemoryDevice,
    fail_write: Arc<AtomicBool>,
    corrupt_read: Arc<AtomicBool>,
    metadata_only: bool,
}

impl PageDevice for FaultDevice {
    fn page_size(&self) -> usize { self.inner.page_size() }
    fn read_page(&self, id: PageId, out: &mut [u8]) -> io::Result<()> {
        self.inner.read_page(id, out)?;
        if self.corrupt_read.load(Ordering::Relaxed) { out[HEADER_LEN] ^= 1; }
        Ok(())
    }
    fn write_page(&self, id: PageId, page: &[u8]) -> io::Result<()> {
        if self.fail_write.load(Ordering::Relaxed) && (!self.metadata_only || id.0 < 2) { return Err(io::Error::other("injected write failure")); }
        self.inner.write_page(id, page)
    }
    fn flush(&self) -> io::Result<()> { self.inner.flush() }
}

#[test]
fn io_errors_preserve_root_and_corruption_is_not_missing_data() {
    let fail = Arc::new(AtomicBool::new(false));
    let corrupt = Arc::new(AtomicBool::new(false));
    let mut tree = Tree::new(FaultDevice { inner: MemoryDevice::new(128).unwrap(), fail_write: Arc::clone(&fail), corrupt_read: Arc::clone(&corrupt), metadata_only: false }).unwrap();
    tree.insert(b"a".to_vec(), vec![1]).unwrap();
    let root = tree.root;
    fail.store(true, Ordering::Relaxed);
    assert!(matches!(tree.insert(b"b".to_vec(), vec![2]), Err(TreeError::Storage(_))));
    assert_eq!(tree.root, root);
    assert_eq!(tree.len(), 1);
    assert_eq!(tree.get(b"a").unwrap(), Some(vec![1]));
    assert_eq!(tree.get(b"b").unwrap(), None);
    fail.store(false, Ordering::Relaxed);
    corrupt.store(true, Ordering::Relaxed);
    tree.clear_cache().unwrap();
    assert!(matches!(tree.get(b"a"), Err(TreeError::Storage(_))));
    let mut cursor = tree.scan();
    assert!(matches!(cursor.next(), Some(Err(TreeError::Storage(_)))));
    assert!(cursor.next().is_none());
}

#[test]
fn concurrent_branches_share_no_new_page_ids() {
    let mut tree = small_tree();
    tree.insert(vec![0], vec![0]).unwrap();
    let mut a = tree.clone();
    let mut b = tree.clone();
    std::thread::scope(|scope| {
        scope.spawn(|| { for i in 1..100u8 { a.insert(vec![i], vec![1]).unwrap(); } });
        scope.spawn(|| { for i in 1..100u8 { b.insert(vec![i], vec![2]).unwrap(); } });
    });
    assert_eq!(tree.len(), 1);
    assert_ne!(a.root, b.root);
    assert_eq!(a.get(&[50]).unwrap(), Some(vec![1]));
    assert_eq!(b.get(&[50]).unwrap(), Some(vec![2]));
    check(&a);
    check(&b);
}

#[test]
fn overflow_values_and_snapshot_reuse() {
    let mut tree = Tree::new(MemoryDevice::new(256).unwrap()).unwrap();
    let value: Vec<u8> = (0..16000).map(|i| (i % 251) as u8).collect();
    tree.insert(b"large".to_vec(), value.clone()).unwrap();
    let old = tree.clone();
    assert_eq!(tree.insert(b"large".to_vec(), b"small".to_vec()).unwrap(), Some(value.clone()));
    let cursor = old.scan();
    tree.reclaim().unwrap();
    assert_eq!(old.get(b"large").unwrap(), Some(value.clone()));
    assert_eq!(cursor.collect::<Result<Vec<_>, _>>().unwrap(), vec![(b"large".to_vec(), value.clone())]);
    drop(old);
    let stats = tree.reclaim().unwrap();
    assert!(stats.newly_free_pages > 10);
    let before = tree.checkpoint().next_page;
    tree.insert(b"other".to_vec(), value.clone()).unwrap();
    assert_eq!(tree.checkpoint().next_page, before);
    assert_eq!(tree.get(b"other").unwrap(), Some(value));
    check(&tree);
}

#[test]
fn compressed_slot_offsets_and_malformed_payloads() {
    let node = Node::Leaf(vec![
        (b"common-prefix-a".to_vec(), Cell::Inline(vec![1])),
        (b"common-prefix-b".to_vec(), Cell::Inline(vec![2])),
    ]);
    let (kind, mut payload) = node.encode().unwrap();
    assert_eq!(payload.len(), node.size());
    assert!(payload.len() < 4 + 2 * (10 + 15 + 1));
    assert_eq!(Node::decode(kind, &payload, PageId(10), 128).unwrap().len(), 2);
    payload[4] = 0;
    assert!(Node::decode(kind, &payload, PageId(10), 128).is_err());
}

#[test]
fn durable_slots_survive_reclamation_and_reopen() {
    let path = std::env::temp_dir().join(format!("calamus-durable-{}-{}.db", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    {
        let mut tree = Tree::create_file(&path).unwrap();
        tree.insert(b"a".to_vec(), vec![3; 10000]).unwrap();
        tree.publish(Generation(1)).unwrap();
        let old = tree.clone();
        tree.insert(b"a".to_vec(), vec![4; 10000]).unwrap();
        tree.publish(Generation(2)).unwrap();
        tree.reclaim().unwrap();
        assert_eq!(old.get(b"a").unwrap(), Some(vec![3; 10000]));
        tree.insert(b"unpublished".to_vec(), vec![5; 10000]).unwrap();
    }
    {
        let mut tree = Tree::open_file(&path).unwrap();
        assert_eq!(tree.durable_generation().unwrap(), Some(Generation(2)));
        assert_eq!(tree.get(b"a").unwrap(), Some(vec![4; 10000]));
        assert_eq!(tree.get(b"unpublished").unwrap(), None);
        tree.insert(b"a".to_vec(), vec![6; 10000]).unwrap();
        tree.publish(Generation(3)).unwrap();
        tree.reclaim().unwrap();
    }
    // Simulate a torn newest metadata slot. The preceding root must survive.
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.seek(SeekFrom::Start(DEFAULT_PAGE_SIZE as u64)).unwrap();
        f.write_all(b"BAD!").unwrap();
        f.sync_all().unwrap();
    }
    {
        let tree = Tree::open_file(&path).unwrap();
        assert_eq!(tree.durable_generation().unwrap(), Some(Generation(2)));
        assert_eq!(tree.get(b"a").unwrap(), Some(vec![4; 10000]));
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn ambiguous_publication_freezes_writes_and_reclamation() {
    let fail = Arc::new(AtomicBool::new(false));
    let mut tree = Tree::create_durable(FaultDevice { inner: MemoryDevice::new(256).unwrap(), fail_write: Arc::clone(&fail), corrupt_read: Arc::new(AtomicBool::new(false)), metadata_only: true }).unwrap();
    tree.insert(b"a".to_vec(), vec![1]).unwrap();
    fail.store(true, Ordering::Relaxed);
    assert!(matches!(tree.publish(Generation(1)), Err(TreeError::PublicationUncertain)));
    assert!(matches!(tree.reclaim(), Err(TreeError::PublicationUncertain)));
    assert!(matches!(tree.insert(b"b".to_vec(), vec![2]), Err(TreeError::PublicationUncertain)));
}

#[test]
fn incremental_collection_survives_concurrent_mutations() {
    let mut tree = Tree::new(MemoryDevice::new(256).unwrap()).unwrap();
    for i in 0..60u8 { tree.insert(vec![i], vec![i; 600]).unwrap(); }
    let old = tree.clone();
    for i in 0..30u8 { tree.remove(&[i]).unwrap(); }
    let before = tree.checkpoint().next_page;
    assert!(!tree.reclaim_step(1).unwrap().complete);
    tree.insert(vec![99], vec![99; 1000]).unwrap();
    assert!(tree.checkpoint().next_page > before);
    loop {
        let step = tree.reclaim_step(7).unwrap();
        assert!(step.work <= 7);
        if step.complete { assert!(step.free_pages > 0); break; }
    }
    assert_eq!(old.get(&[10]).unwrap(), Some(vec![10; 600]));
    assert_eq!(tree.get(&[10]).unwrap(), None);
    assert_eq!(tree.get(&[99]).unwrap(), Some(vec![99; 1000]));
    let before = tree.checkpoint().next_page;
    tree.insert(vec![100], vec![100; 600]).unwrap();
    assert_eq!(tree.checkpoint().next_page, before);
    check(&tree);
    check(&old);
}

#[test]
fn group_metadata_alternates_physical_slots_independently_of_generation() {
    let path = std::env::temp_dir().join(format!("calamus-meta-{}-{}.db", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    {
        let mut tree = Tree::create_file(&path).unwrap();
        tree.insert(b"a".to_vec(), vec![1; 12000]).unwrap();
        tree.publish_batch(Generation(1), Generation(2), b"first group").unwrap();
        tree.insert(b"a".to_vec(), vec![2; 12000]).unwrap();
        tree.reclaim().unwrap();
        tree.publish_batch(Generation(3), Generation(4), b"second group").unwrap();
        assert_eq!(tree.durable_feed().unwrap(), b"second group");
    }
    {
        let tree = Tree::open_file(&path).unwrap();
        assert_eq!(tree.durable_generation().unwrap(), Some(Generation(4)));
        assert_eq!(tree.durable_feed().unwrap(), b"second group");
        assert_eq!(tree.get(b"a").unwrap(), Some(vec![2; 12000]));
        tree.reclaim().unwrap();
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn sorted_bulk_load_is_compact_and_snapshot_safe(){
    let mut tree=Tree::new(MemoryDevice::new(256).unwrap()).unwrap();let old=tree.clone();
    tree.bulk_load_sorted((0..1000u16).map(|i|(i.to_be_bytes().to_vec(),vec![i as u8;12]))).unwrap();
    assert_eq!(tree.len(),1000);assert!(old.is_empty());check(&tree);
    assert!(tree.checkpoint().next_page.0<400);
    assert_eq!(tree.get(&999u16.to_be_bytes()).unwrap(),Some(vec![999u16 as u8;12]));
    let mut bad=Tree::default();
    assert!(matches!(bad.bulk_load_sorted([(vec![2],vec![1]),(vec![1],vec![2])]),Err(TreeError::UnsortedBulkInput)));
    assert!(bad.is_empty());
}

#[test]
fn segmented_feed_reuses_retained_pages_and_reclaims_expired_segments(){
    let mut tree=Tree::create_durable(MemoryDevice::new(256).unwrap()).unwrap();
    tree.insert(b"key".to_vec(),vec![1]).unwrap();
    let mut parts=vec![(1,vec![1;1000]),(2,vec![2;1000]),(3,vec![3;1000])];
    tree.publish_feed_segments(Generation(1),Generation(3),b"header",&parts).unwrap();
    let before=tree.checkpoint().next_page.0;
    parts.push((4,vec![4;1000]));
    tree.publish_feed_segments(Generation(4),Generation(4),b"header",&parts).unwrap();
    // A new 1000-byte segment uses five pages and the small manifest one.
    // Rewriting the three retained segments would need fifteen more pages.
    assert!(tree.checkpoint().next_page.0-before<=7);
    let mut expected=b"header".to_vec();for (_,bytes) in &parts{expected.extend(bytes);}
    assert_eq!(tree.durable_feed().unwrap(),expected);
    parts.drain(..2);
    tree.publish_feed_segments(Generation(5),Generation(5),b"next",&parts).unwrap();
    while !tree.reclaim_step(32).unwrap().complete {}
    tree.insert(b"another".to_vec(),vec![8;1000]).unwrap();
    tree.publish_feed_segments(Generation(6),Generation(6),b"next",&parts).unwrap();
    tree.reclaim().unwrap();
    let mut expected=b"next".to_vec();for (_,bytes) in &parts{expected.extend(bytes);}
    assert_eq!(tree.durable_feed().unwrap(),expected);
}
