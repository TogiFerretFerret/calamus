use calamus::{Database,SyncStore,SyncError,ImportResult,Generation,TxnError};
#[test]
fn imports_checkpoints_edits_and_outbox_are_atomic(){
    let path=std::env::temp_dir().join(format!("calamus-sync-{}-{}.db",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let store=SyncStore::new("synthetic","school","assignments");
    {
        let db=Database::create_file(&path).unwrap();
        let failed=store.import(&db,None,b"cursor1",|tx|{tx.put(b"assignment/1".to_vec(),b"math".to_vec()).unwrap();Err("failure")});
        assert!(matches!(failed,Err(SyncError::Application(_))));
        let tx=db.begin().unwrap();assert_eq!(store.checkpoint(&tx).unwrap(),None);assert_eq!(tx.get(b"assignment/1").unwrap(),None);tx.abort();
        assert_eq!(store.import(&db,None,b"cursor1",|tx|{tx.put(b"assignment/1".to_vec(),b"math".to_vec())?;Ok::<(),TxnError>(())}).unwrap(),ImportResult::Applied(Generation(1)));
        assert_eq!(store.import::<()>(&db,None,b"cursor1",|_|panic!("duplicate applied")).unwrap(),ImportResult::AlreadyApplied);
        store.local_edit(&db,b"edit1",b"complete",|tx|{tx.put(b"task/1".to_vec(),b"done".to_vec())?;Ok::<(),TxnError>(())}).unwrap();
    }
    {
        let db=Database::open_file(&path).unwrap();let tx=db.begin().unwrap();
        assert_eq!(store.checkpoint(&tx).unwrap(),Some(b"cursor1".to_vec()));assert_eq!(tx.get(b"task/1").unwrap(),Some(b"done".to_vec()));
        assert_eq!(store.pending(&tx,10,10000).unwrap()[0].id,b"edit1");tx.abort();
        assert!(matches!(store.acknowledge(&db,b"edit1",b"wrong"),Err(SyncError::OutboxConflict)));
        assert!(store.acknowledge(&db,b"edit1",b"complete").unwrap());assert!(!store.acknowledge(&db,b"edit1",b"complete").unwrap());
    }
    std::fs::remove_file(path).unwrap();
}
