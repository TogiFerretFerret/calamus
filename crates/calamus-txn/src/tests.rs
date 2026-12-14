use super::*;
use calamus_tree::Tree;

fn put(db: &Database, key: &[u8], value: &[u8]) -> Generation {
    let mut tx = db.begin().unwrap();
    tx.put(key.to_vec(), value.to_vec()).unwrap();
    tx.commit().unwrap()
}

#[test]
fn disjoint_stale_writers_rebase_without_allocating_during_execution() {
    let db = Database::default();
    let old = db.snapshot().unwrap();
    let initial = old.tree().checkpoint();
    let mut a = db.begin().unwrap();
    let mut b = db.begin().unwrap();
    a.put(b"a".to_vec(), vec![1]).unwrap();
    b.put(b"b".to_vec(), vec![2]).unwrap();
    assert_eq!(a.get(b"a").unwrap(), Some(vec![1]));
    assert_eq!(old.tree().checkpoint(), initial);
    assert_eq!(a.commit().unwrap(), Generation(1));
    assert_eq!(b.commit().unwrap(), Generation(2));
    let now = db.snapshot().unwrap();
    assert_eq!(now.tree().get(b"a").unwrap(), Some(vec![1]));
    assert_eq!(now.tree().get(b"b").unwrap(), Some(vec![2]));
    assert_eq!(old.tree().get(b"a").unwrap(), None);
    assert_eq!(db.history_stats().unwrap().retained_commits, 0);
}

#[test]
fn same_key_write_conflicts_and_absent_reads_are_tracked() {
    let db = Database::default();
    let mut a = db.begin().unwrap();
    let mut b = db.begin().unwrap();
    a.put(b"x".to_vec(), vec![1]).unwrap();
    b.put(b"x".to_vec(), vec![2]).unwrap();
    a.commit().unwrap();
    assert!(matches!(b.commit(), Err(TxnError::Conflict { kind: ConflictKind::WriteWrite, .. })));
    let mut a = db.begin().unwrap();
    assert_eq!(a.get(b"missing").unwrap(), None);
    put(&db, b"missing", b"now present");
    a.put(b"independent".to_vec(), vec![3]).unwrap();
    assert!(matches!(a.commit(), Err(TxnError::Conflict { kind: ConflictKind::ReadWrite, .. })));
}

#[test]
fn empty_predicate_and_exclusive_upper_bound() {
    let db = Database::default();
    let mut a = db.begin().unwrap();
    let mut b = db.begin().unwrap();
    assert!(a.prefix(b"block/").unwrap().is_empty());
    assert!(b.prefix(b"block/").unwrap().is_empty());
    a.put(b"block/a".to_vec(), vec![1]).unwrap();
    b.put(b"block/b".to_vec(), vec![1]).unwrap();
    a.commit().unwrap();
    assert!(matches!(b.commit(), Err(TxnError::Conflict { kind: ConflictKind::Predicate, .. })));
    let mut tx = db.begin().unwrap();
    assert!(tx.range(Some(b"k"), Some(b"m")).unwrap().is_empty());
    put(&db, b"m", b"outside");
    tx.put(b"z".to_vec(), vec![1]).unwrap();
    tx.commit().unwrap();
    assert!(matches!(db.begin().unwrap().range(Some(b"z"),Some(b"a")), Err(TxnError::InvalidRange)));
}

#[test]
fn overlay_scan_order_deletion_and_abort() {
    let db = Database::default();
    put(&db, b"a", b"one");
    put(&db, b"ab", b"two");
    put(&db, b"z", b"three");
    let mut tx = db.begin().unwrap();
    tx.delete(b"a").unwrap();
    tx.put(b"ac".to_vec(), b"four".to_vec()).unwrap();
    tx.put(b"ab".to_vec(), b"changed".to_vec()).unwrap();
    assert_eq!(tx.prefix(b"a").unwrap(), vec![(b"ab".to_vec(), b"changed".to_vec()), (b"ac".to_vec(), b"four".to_vec())]);
    tx.abort();
    assert_eq!(db.snapshot().unwrap().tree().get(b"a").unwrap(), Some(b"one".to_vec()));
    assert_eq!(db.snapshot().unwrap().tree().get(b"ac").unwrap(), None);
}

#[test]
fn aba_and_delete_phantoms_conflict() {
    let db = Database::default();
    put(&db, b"x", b"old");
    let mut tx = db.begin().unwrap();
    assert_eq!(tx.get(b"x").unwrap(), Some(b"old".to_vec()));
    put(&db, b"x", b"new");
    put(&db, b"x", b"old");
    tx.put(b"y".to_vec(), vec![1]).unwrap();
    assert!(matches!(tx.commit(), Err(TxnError::Conflict { kind: ConflictKind::ReadWrite, .. })));
    let mut tx = db.begin().unwrap();
    assert_eq!(tx.range(Some(b"x"), Some(b"z")).unwrap().len(), 1);
    let mut writer = db.begin().unwrap();
    writer.delete(b"x").unwrap();
    writer.commit().unwrap();
    tx.put(b"a".to_vec(), vec![1]).unwrap();
    assert!(matches!(tx.commit(), Err(TxnError::Conflict { kind: ConflictKind::Predicate, .. })));
}

#[test]
fn history_pins_and_commit_order_dependencies() {
    let db = Database::default();
    let pin = db.begin().unwrap();
    put(&db, b"x", b"1");
    let mut tx = db.begin().unwrap();
    assert_eq!(tx.get(b"x").unwrap(), Some(b"1".to_vec()));
    tx.put(b"y".to_vec(), b"2".to_vec()).unwrap();
    tx.commit().unwrap();
    put(&db, b"x", b"3");
    let edges = db.dependencies().unwrap();
    assert!(edges.contains(&Dependency { earlier: Generation(1), later: Generation(2), kind: DependencyKind::WriteRead }));
    assert!(edges.contains(&Dependency { earlier: Generation(2), later: Generation(3), kind: DependencyKind::ReadWrite }));
    assert!(edges.contains(&Dependency { earlier: Generation(1), later: Generation(3), kind: DependencyKind::WriteWrite }));
    assert!(edges.iter().all(|edge| edge.earlier < edge.later));
    let stats = db.history_stats().unwrap();
    assert_eq!(stats.oldest_active, Some(Generation(0)));
    assert_eq!(stats.retained_commits, 3);
    drop(pin);
    let stats = db.history_stats().unwrap();
    assert_eq!(stats.retained_commits, 0);
    assert_eq!(stats.tracked_keys, 0);
    assert!(db.dependencies().unwrap().is_empty());
}

#[test]
fn read_only_snapshot_serializes_at_acquisition() {
    let db = Database::default();
    let tx = db.begin().unwrap();
    put(&db, b"x", b"new");
    assert_eq!(tx.get(b"x").unwrap(), None);
    assert_eq!(tx.commit().unwrap(), Generation(0));
}

#[test]
fn change_feed_retention_and_aborts() {
    let db = Database::default();
    put(&db, b"x", b"one");
    let mut abort = db.begin().unwrap();
    abort.put(b"hidden".to_vec(), vec![0]).unwrap();
    abort.abort();
    put(&db, b"x", b"two");
    let ChangeFeed::Batches(batches) = db.changes_since(Generation(0)).unwrap() else { panic!("expected batches") };
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[1].changes, vec![Change { key: b"x".to_vec(), before: Some(b"one".to_vec()), after: Some(b"two".to_vec()) }]);
    for i in 0..257u16 { put(&db, b"x", &i.to_be_bytes()); }
    assert!(matches!(db.changes_since(Generation(0)).unwrap(), ChangeFeed::ResetRequired { .. }));
    assert!(db.history_stats().unwrap().feed_batches <= 256);
    assert!(matches!(db.changes_since(Generation(u64::MAX)), Err(TxnError::FutureGeneration)));
}

#[test]
fn concurrent_disjoint_writers_and_pinned_snapshot() {
    let db = Database::default();
    let old = db.snapshot().unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(16));
    std::thread::scope(|scope| {
        for i in 0..16u8 {
            let db = db.clone();
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                let mut tx = db.begin().unwrap();
                tx.put(vec![i], vec![i]).unwrap();
                barrier.wait();
                tx.commit().unwrap();
            });
        }
    });
    assert_eq!(db.snapshot().unwrap().generation(), Generation(16));
    assert_eq!(db.snapshot().unwrap().tree().len(), 16);
    assert_eq!(old.tree().len(), 0);
}

#[test]
fn exhaustive_two_writer_read_write_histories() {
    // Enumerate all single-point read/write patterns for two overlapping
    // transactions on two keys, both commit orders, including missing reads.
    // Compare every successful history to its actual commit-order serial model.
    for first_reads in 0..4u8 {
        for second_reads in 0..4u8 {
            for first_writes in 1..4u8 {
                for second_writes in 1..4u8 {
                    for reverse in [false, true] {
                        let db = Database::from_tree(Tree::default()).unwrap();
                        let mut a = db.begin().unwrap();
                        let mut b = db.begin().unwrap();
                        let mut observed = [Vec::new(), Vec::new()];
                        for key in 0..2u8 {
                            if first_reads & (1 << key) != 0 { observed[0].push((key, a.get(&[key]).unwrap())); }
                            if second_reads & (1 << key) != 0 { observed[1].push((key, b.get(&[key]).unwrap())); }
                        }
                        for key in 0..2u8 {
                            if first_writes & (1 << key) != 0 { a.put(vec![key], vec![1]).unwrap(); }
                            if second_writes & (1 << key) != 0 { b.put(vec![key], vec![2]).unwrap(); }
                        }
                        let order = if reverse { [1usize, 0] } else { [0, 1] };
                        let results = if reverse { let b = b.commit(); [a.commit(), b] } else { [a.commit(), b.commit()] };
                        let masks = [first_writes, second_writes];
                        let mut model = BTreeMap::new();
                        for i in order {
                            if results[i].is_ok() {
                                for (key, value) in &observed[i] { assert_eq!(model.get(key), value.as_ref()); }
                                for key in 0..2u8 {
                                    if masks[i] & (1 << key) != 0 { model.insert(key, vec![i as u8 + 1]); }
                                }
                            }
                        }
                        let actual = db.snapshot().unwrap().tree().scan().collect::<Result<Vec<_>, _>>().unwrap();
                        assert_eq!(actual, model.into_iter().map(|(k,v)| (vec![k],v)).collect::<Vec<_>>());
                    }
                }
            }
        }
    }
}
