# Typed collections and queries

```rust
use calamus::{CalamusRecord, Database, ManagedCollection,
    codec::Codec, schema::Index, expr::FieldPredicate, plan::TypedQuery};

#[derive(CalamusRecord)]
struct Assignment { due: i64, course: String, done: bool }

// Implement Codec<Assignment> using your selected serialization format.
// Given assignment_codec implementing Codec<Assignment>:
let db = Database::default();
let mut tx = db.begin().unwrap();
let assignments = ManagedCollection::create(
    &mut tx, "assignments", "assignment-v1", assignment_codec,
    vec![Index { name: "course_due".into(),
        fields: vec!["course".into(), "due".into()], unique: false }],
).unwrap();
assignments.put(&mut tx, b"1", &Assignment {
    due: 10, course: "math".into(), done: false,
}).unwrap();
tx.commit().unwrap();

let tx = db.begin().unwrap();
let query = TypedQuery::new()
    .filter(Assignment::field_course().eq("math".into())
        .and(Assignment::field_due().ge(5)))
    .order_by(Assignment::field_due(), false)
    .limit(50);
let rows = assignments.query(&tx, &query).unwrap();
```

The descriptor is persisted with file-backed databases. Open it later
with the same codec identity and compatible record metadata. Use project()
for selected/distinct scalar results. Use explain() to inspect index
access. TypedSubscription::subscribe accepts a collection handle and
TypedQuery and delivers ordered projection replacements. Raw transaction
APIs must not touch the managed reserved namespace. The snippet assumes
an application-provided codec; see tests/managed.rs for a complete example.
