use calamus_exec::execute_transaction;
use calamus_plan::{Expr, Query, plan};
use calamus_txn::{ConflictKind, Database, TxnError};

#[test]
fn limited_query_tracks_full_predicate() {
    let db = Database::default();
    let mut tx = db.begin().unwrap();
    tx.put(b"a1".to_vec(), vec![1]).unwrap();
    tx.commit().unwrap();
    let mut reader = db.begin().unwrap();
    let query = plan(Query { predicate: Expr::KeyPrefix(b"a".to_vec()), limit: Some(1) });
    assert_eq!(execute_transaction(&reader, &query).unwrap().len(), 1);
    let mut writer = db.begin().unwrap();
    writer.put(b"a2".to_vec(), vec![2]).unwrap();
    writer.commit().unwrap();
    reader.put(b"z".to_vec(), vec![3]).unwrap();
    assert!(matches!(reader.commit(), Err(TxnError::Conflict { kind: ConflictKind::Predicate, .. })));
}
