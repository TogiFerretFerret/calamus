# Calamus

A pure-Rust, embedded, transactional, reactive database engine from Hawk².

Calamus targets local-first applications, with Talon as its first intended consumer. It is independent of Talon and its application schema.

## Status

Pre-alpha. All 21 crates contain basic implementations. The database uses a page-backed copy-on-write B+ tree with a memory device by default. File databases use checksummed alternating superblocks and flush-before-publication commits. Crash-boundary tests are a baseline, not a production durability certification. Do not use for irreplaceable data. APIs and formats are unstable; performance targets are unmeasured.

## Quick start

```rust
use calamus::{Database, plan::{Expr, Query, plan}, exec::execute};

let db = Database::default();
let mut tx = db.begin().unwrap();
tx.put(b"assignment/1".to_vec(), b"Math homework".to_vec()).unwrap();
tx.commit().unwrap();

let query = plan(Query {
    predicate: Expr::KeyPrefix(b"assignment/".to_vec()),
    limit: Some(10),
});
let rows = execute(&db.snapshot().unwrap(), &query).unwrap();
assert_eq!(rows.len(), 1);
```

The tree uses immutable encoded pages and commit-order serializable optimistic transaction validation. Old snapshots retain their root page IDs. The pager uses a bounded CLOCK cache, nodes use compressed slot directories, and large values use overflow pages. Explicit reclamation protects live snapshots and both recovery roots. Independent stale writers rebase and commit; newer changes to read points, predicates or written keys cause conflicts. Live queries poll snapshots and produce row deltas. Schema and catalog metadata are not durably stored or enforced by the reference transaction engine.

For file-backed transactions:

```rust
let db = calamus::Database::create_file("calamus.db").unwrap();
let mut tx = db.begin().unwrap();
tx.put(b"key".to_vec(), vec![42; 10_000]).unwrap();
tx.commit().unwrap();
drop(db);
let db = calamus::Database::open_file("calamus.db").unwrap();
assert_eq!(db.snapshot().unwrap().tree().get(b"key").unwrap(), Some(vec![42; 10_000]));
```

File devices hold exclusive advisory OS locks; other programs must honor them. Unix creation also syncs the parent directory. The default page size is 4096 bytes. Reclaim explicitly with `db.reclaim()`; periodic reclamation also runs before every 64th dirty commit. The current disk format is incompatible with earlier experimental tree checkpoints.

See [crate boundaries](docs/crates.md), [architecture](docs/rfcs/0001-architecture.md) and [current semantics](docs/reference.md), and [RFC implementation status](docs/rfc-status.md).

## Development

Rust edition 2024, minimum Rust 1.89; no external dependencies.

```sh
cargo run -p calamus-cli -- demo
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

Licensed under [MIT](LICENSE).
