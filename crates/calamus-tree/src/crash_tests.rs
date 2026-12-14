use super::*;
use std::{collections::BTreeMap, io, sync::{Arc, Mutex}};

#[derive(Clone, Copy, Debug)]
enum Failure { BeforeDataFlush, AfterDataFlush, TornSuperblock, BeforeMetadataFlush, AfterMetadataFlush }

#[derive(Default)]
struct Disk {
    stable: BTreeMap<PageId, Vec<u8>>,
    volatile: BTreeMap<PageId, Vec<u8>>,
    failure: Option<Failure>,
    flushes: usize,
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
