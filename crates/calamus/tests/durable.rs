use calamus::{Database, Generation};

#[test]
fn durable_transaction_publication_and_abort() {
    let path = std::env::temp_dir().join(format!("calamus-db-{}-{}.db", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    {
        let db = Database::create_file(&path).unwrap();
        let mut tx = db.begin().unwrap();
        tx.put(b"committed".to_vec(), vec![1; 12000]).unwrap();
        assert_eq!(tx.commit().unwrap(), Generation(1));
        let mut tx = db.begin().unwrap();
        tx.put(b"aborted".to_vec(), vec![2; 12000]).unwrap();
        tx.abort();
        db.reclaim().unwrap();
    }
    {
        let db = Database::open_file(&path).unwrap();
        assert_eq!(db.snapshot().unwrap().generation(), Generation(1));
        let mut tx = db.begin().unwrap();
        assert_eq!(tx.get(b"committed").unwrap(), Some(vec![1; 12000]));
        assert_eq!(tx.get(b"aborted").unwrap(), None);
        tx.put(b"next".to_vec(), vec![3]).unwrap();
        assert_eq!(tx.commit().unwrap(), Generation(2));
    }
    std::fs::remove_file(path).unwrap();
}
