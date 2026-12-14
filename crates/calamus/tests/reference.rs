use calamus::{CalamusRecord, Collection, Database, Generation, catalog::Catalog, codec::Utf8,
    plan::{Expr, Query, plan}, reactive::{Change, LiveQuery}, schema::Record};

#[derive(CalamusRecord)]
struct Assignment;

#[test]
fn typed_collections_query_and_reactivity() {
    assert_eq!(Assignment::NAME, "Assignment");
    let db = Database::default();
    let mut catalog = Catalog::default();
    let assignments = catalog.create("assignments").unwrap();
    let courses = catalog.create("courses").unwrap();
    let a = Collection::new(assignments, Utf8);
    let c = Collection::new(courses, Utf8);
    let p = plan(Query { predicate: Expr::KeyPrefix(assignments.key(b"")), limit: Some(10) });
    let mut live = LiveQuery::subscribe(db.clone(), p).unwrap();
    let mut tx = db.begin().unwrap();
    a.put(&mut tx, b"1", &"Math homework".to_owned()).unwrap();
    c.put(&mut tx, b"1", &"Math".to_owned()).unwrap();
    assert_eq!(a.get_in(&tx, b"1").unwrap().as_deref(), Some("Math homework"));
    assert_eq!(live.poll().unwrap(), None);
    assert_eq!(tx.commit().unwrap(), Generation(1));
    let snapshot = db.snapshot().unwrap();
    assert_eq!(a.get(&snapshot, b"1").unwrap().as_deref(), Some("Math homework"));
    assert_eq!(c.get(&snapshot, b"1").unwrap().as_deref(), Some("Math"));
    assert_eq!(live.poll().unwrap().unwrap().changes, vec![
        Change::Insert((assignments.key(b"1"), b"Math homework".to_vec())),
    ]);
    assert_eq!(live.rows().len(), 1);
    let mut tx = db.begin().unwrap();
    assert!(a.delete(&mut tx, b"1").unwrap());
    tx.commit().unwrap();
    assert!(a.get(&db.snapshot().unwrap(), b"1").unwrap().is_none());
    assert!(c.get(&db.snapshot().unwrap(), b"1").unwrap().is_some());
}
