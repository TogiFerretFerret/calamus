use calamus::{Database,Generation,BlobStore,BlobRef,BlobError};
static NONCE:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
fn temp()->std::path::PathBuf{let p=std::env::temp_dir().join(format!("calamus-maint-{}-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos(),NONCE.fetch_add(1,std::sync::atomic::Ordering::Relaxed)));std::fs::create_dir(&p).unwrap();p}
#[test]
fn backup_preserves_rows_feed_and_generation_without_overwrite(){
    let root=temp();let source=root.join("source");let destination=root.join("backup");
    let db=Database::create_file(&source).unwrap();
    for i in 0..10u8{let mut tx=db.begin().unwrap();tx.put(vec![i],vec![i;4096]).unwrap();tx.commit().unwrap();}
    let report=db.backup_to(&destination).unwrap();assert_eq!(report.generation,Generation(10));assert_eq!(report.records,10);
    assert!(db.backup_to(&destination).is_err());
    let restored=Database::open_file(&destination).unwrap();
    assert_eq!(restored.changes_since(Generation(0)).unwrap(),db.changes_since(Generation(0)).unwrap());
    assert_eq!(restored.snapshot().unwrap().tree().scan().collect::<Result<Vec<_>,_>>().unwrap(),db.snapshot().unwrap().tree().scan().collect::<Result<Vec<_>,_>>().unwrap());
    drop(restored);drop(db);std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn external_blobs_are_immutable_and_checked(){
    let root=temp();let store=BlobStore::open(&root).unwrap();
    let result=store.put([7;16],b"attachment");
    #[cfg(windows)] if matches!(result,Err(BlobError::Io(_))){std::fs::remove_dir_all(root).unwrap();return;}
    let reference=result.unwrap();assert_eq!(BlobRef::decode(&reference.encode()),Some(reference));
    assert_eq!(store.read(reference,100).unwrap(),b"attachment");assert!(matches!(store.read(reference,1),Err(BlobError::TooLarge)));
    assert!(store.put([7;16],b"replacement").is_err());std::fs::remove_dir_all(root).unwrap();
}
