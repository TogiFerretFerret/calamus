use super::*;
use std::{collections::BTreeMap, io, sync::{Arc, Mutex}};

#[derive(Clone, Copy, Debug)]
enum Failure { BeforeDataFlush, AfterDataFlush, TornSuperblock, BeforeMetadataFlush, AfterMetadataFlush, TornData(usize), PersistedSuperblock }

#[derive(Default)]
struct Disk {
    stable: BTreeMap<PageId, Vec<u8>>,
    volatile: BTreeMap<PageId, Vec<u8>>,
    failure: Option<Failure>,
    flushes: usize,
    writes: usize,
}

struct SimDevice(Arc<Mutex<Disk>>);

impl PageDevice for SimDevice {
    fn page_size(&self) -> usize { 256 }
    fn read_page(&self, id: PageId, out: &mut [u8]) -> io::Result<()> {
        let disk = self.0.lock().unwrap();
        let page = disk.volatile.get(&id).ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        out.copy_from_slice(page);
        Ok(())
    }
    fn write_page(&self, id: PageId, page: &[u8]) -> io::Result<()> {
        let mut disk = self.0.lock().unwrap();
        disk.writes += 1;
        if id.0 >= 2 && matches!(disk.failure, Some(Failure::TornData(n)) if n == disk.writes) {
            let mut torn = page.to_vec();
            torn[0] ^= 1;
            disk.stable.insert(id, torn);
            return Err(io::Error::other("simulated torn data/auxiliary page"));
        }
        if id.0 < 2 && matches!(disk.failure, Some(Failure::PersistedSuperblock)) {
            disk.stable.insert(id, page.to_vec());
            return Err(io::Error::other("superblock persisted before write error"));
        }
        if id.0 < 2 && matches!(disk.failure, Some(Failure::TornSuperblock)) {
            let mut torn = page.to_vec();
            torn[0] ^= 1;
            disk.stable.insert(id, torn);
            return Err(io::Error::other("simulated torn metadata"));
        }
        disk.volatile.insert(id, page.to_vec());
        Ok(())
    }
    fn flush(&self) -> io::Result<()> {
        let mut disk = self.0.lock().unwrap();
        disk.flushes += 1;
        let before = matches!((disk.failure, disk.flushes),
            (Some(Failure::BeforeDataFlush), 1) | (Some(Failure::BeforeMetadataFlush), 2));
        let after = matches!((disk.failure, disk.flushes),
            (Some(Failure::AfterDataFlush), 1) | (Some(Failure::AfterMetadataFlush), 2));
        if before { return Err(io::Error::other("flush failed before persistence")); }
        disk.stable = disk.volatile.clone();
        if after { return Err(io::Error::other("flush failed after persistence")); }
        Ok(())
    }
}

#[test]
fn publication_crash_boundaries() {
    for failure in [Failure::BeforeDataFlush, Failure::AfterDataFlush, Failure::TornSuperblock,
        Failure::BeforeMetadataFlush, Failure::AfterMetadataFlush] {
        let disk = Arc::new(Mutex::new(Disk::default()));
        {
            let mut tree = Tree::create_durable(SimDevice(Arc::clone(&disk))).unwrap();
            tree.insert(b"key".to_vec(), vec![1; 1500]).unwrap();
            tree.publish(Generation(1)).unwrap();
            tree.insert(b"key".to_vec(), vec![2; 1500]).unwrap();
            tree.reclaim().unwrap();
            {
                let mut state = disk.lock().unwrap();
                state.failure = Some(failure);
                state.flushes = 0;
            }
            assert!(matches!(tree.publish(Generation(2)), Err(TreeError::PublicationUncertain)), "{failure:?}");
        }
        {
            let mut state = disk.lock().unwrap();
            state.volatile = state.stable.clone();
            state.failure = None;
        }
        let tree = Tree::recover(SimDevice(Arc::clone(&disk))).unwrap();
        let new = matches!(failure, Failure::AfterMetadataFlush);
        assert_eq!(tree.durable_generation().unwrap(), Some(Generation(if new { 2 } else { 1 })), "{failure:?}");
        assert_eq!(tree.get(b"key").unwrap(), Some(vec![if new { 2 } else { 1 }; 1500]));
    }
}

#[test]
fn crash_matrix_group_data_and_auxiliary_page_writes() {
    let failures = [
        Failure::TornData(1), Failure::TornData(2), Failure::TornData(3),
        Failure::BeforeDataFlush, Failure::AfterDataFlush, Failure::TornSuperblock,
        Failure::BeforeMetadataFlush, Failure::AfterMetadataFlush, Failure::PersistedSuperblock,
    ];
    for failure in failures {
        let disk = Arc::new(Mutex::new(Disk::default()));
        let previous = vec![1; 1800];
        let next = vec![2; 1800];
        {
            let mut tree = Tree::create_durable(SimDevice(Arc::clone(&disk))).unwrap();
            tree.insert(b"key".to_vec(), previous.clone()).unwrap();
            tree.publish_batch(Generation(1), Generation(2), b"old feed").unwrap();
            tree.insert(b"key".to_vec(), next.clone()).unwrap();
            tree.reclaim().unwrap();
            {
                let mut state = disk.lock().unwrap();
                state.failure = Some(failure);
                state.flushes = 0;
                state.writes = 0;
            }
            let result = tree.publish_batch(Generation(3), Generation(5), &vec![9; 1400]);
            if matches!(failure, Failure::TornData(_)) {
                assert!(matches!(result, Err(TreeError::Storage(_))), "{failure:?}");
            } else {
                assert!(matches!(result, Err(TreeError::PublicationUncertain)), "{failure:?}");
            }
        }
        {
            let mut state = disk.lock().unwrap();
            state.volatile = state.stable.clone();
            state.failure = None;
        }
        let tree = Tree::recover(SimDevice(Arc::clone(&disk))).unwrap();
        let new = matches!(failure, Failure::AfterMetadataFlush | Failure::PersistedSuperblock);
        assert_eq!(tree.durable_generation().unwrap(), Some(Generation(if new { 5 } else { 2 })), "{failure:?}");
        assert_eq!(tree.get(b"key").unwrap(), Some(if new { next } else { previous }));
        assert_eq!(tree.durable_feed().unwrap(), if new { vec![9;1400] } else { b"old feed".to_vec() });
        tree.reclaim().unwrap();
    }
}

#[test]
fn torn_unpublished_data_does_not_destroy_prior_root() {
    let disk = Arc::new(Mutex::new(Disk::default()));
    {
        let mut tree = Tree::create_durable(SimDevice(Arc::clone(&disk))).unwrap();
        tree.insert(b"key".to_vec(), vec![1; 1500]).unwrap();
        tree.publish(Generation(1)).unwrap();
        tree.reclaim().unwrap();
        {
            let mut d = disk.lock().unwrap();
            d.failure = Some(Failure::TornData(2));
            d.writes = 0;
        }
        assert!(matches!(tree.insert(b"key".to_vec(),vec![2;1500]), Err(TreeError::Storage(_))));
        assert_eq!(tree.get(b"key").unwrap(), Some(vec![1;1500]));
    }
    {
        let mut d = disk.lock().unwrap();
        d.volatile = d.stable.clone();
        d.failure = None;
    }
    let tree = Tree::recover(SimDevice(disk)).unwrap();
    assert_eq!(tree.get(b"key").unwrap(), Some(vec![1;1500]));
}

#[test]
fn segmented_feed_crash_keeps_both_manifest_roots_consistent(){
    for failure in [Failure::BeforeDataFlush,Failure::TornSuperblock,Failure::AfterMetadataFlush]{
        let disk=Arc::new(Mutex::new(Disk::default()));
        let first=vec![(1,vec![7;1000])];
        let second=vec![(1,vec![7;1000]),(2,vec![8;1000])];
        {
            let mut tree=Tree::create_durable(SimDevice(Arc::clone(&disk))).unwrap();
            tree.insert(b"key".to_vec(),vec![1]).unwrap();
            tree.publish_feed_segments(Generation(1),Generation(1),b"first",&first).unwrap();
            tree.insert(b"key".to_vec(),vec![2]).unwrap();
            {let mut d=disk.lock().unwrap();d.failure=Some(failure);d.flushes=0;}
            assert!(matches!(tree.publish_feed_segments(Generation(2),Generation(2),b"second",&second),Err(TreeError::PublicationUncertain)));
        }
        {let mut d=disk.lock().unwrap();d.failure=None;d.volatile=d.stable.clone();}
        let tree=Tree::recover(SimDevice(disk)).unwrap();
        let new=matches!(failure,Failure::AfterMetadataFlush);
        let (prefix,parts)=if new{(b"second".as_slice(),&second)}else{(b"first".as_slice(),&first)};
        let mut expected=prefix.to_vec();for (_,bytes) in parts{expected.extend(bytes);}
        assert_eq!(tree.durable_feed().unwrap(),expected);
        assert_eq!(tree.get(b"key").unwrap(),Some(vec![if new{2}else{1}]));
        tree.reclaim().unwrap();
    }
}
