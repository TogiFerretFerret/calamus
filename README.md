# Calamus

A pure-Rust, embedded, transactional, reactive database engine from Hawk².

Calamus targets local-first applications, with Talon as its first intended consumer. It is independent of Talon and its application schema.

## Status

Pre-alpha. All 21 crates contain basic implementations. The database uses a page-backed copy-on-write B+ tree with a memory device by default. File-backed trees support explicit checkpoints; transaction root publication is not crash-safe. Do not use for irreplaceable data. APIs and formats are unstable; performance targets are unmeasured.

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

The tree uses immutable encoded pages and coarse optimistic transaction validation. Old snapshots retain their root page IDs. Pages are allocated append-only; reclamation and overflow records are not implemented. Concurrent writes from stale generations are rejected even when disjoint. Live queries poll snapshots and produce row deltas. Schema and catalog metadata are not durably stored or enforced by the reference transaction engine.

See [crate boundaries](docs/crates.md), [architecture](docs/rfcs/0001-architecture.md) and [reference semantics](docs/reference.md).

## Development

Rust edition 2024; no external dependencies.

```sh
cargo run -p calamus-cli -- demo
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

Licensed under [MIT](LICENSE).
