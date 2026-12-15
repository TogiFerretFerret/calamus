# Calamus

A pure-Rust, embedded, transactional, reactive database engine from Hawk².

Calamus targets local-first applications, with Talon as its first intended consumer. It is independent of Talon and its application schema.

## Status

Pre-alpha. All 21 crates contain basic implementations. The database uses a page-backed copy-on-write B+ tree with a memory device by default. File databases use checksummed alternating superblocks and flush-before-publication commits. Crash-boundary tests are a baseline, not a production durability certification. Do not use for irreplaceable data. APIs and formats are unstable; performance targets are not certified. A reproducible benchmark harness is available.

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

The tree uses immutable encoded pages and commit-order serializable optimistic transaction validation. Old snapshots retain their root page IDs. The pager uses a bounded CLOCK cache, nodes use compressed slot directories, and large values use overflow pages. Budgeted incremental reclamation and explicit full sweeps protect live snapshots and both recovery roots. Independent stale writers rebase and commit; newer changes to read points, predicates or written keys cause conflicts. An opt-in experimental MVSG scheduler is available; OCC remains the default. File commits use adaptive group publication and persist the bounded logical change feed. Managed collections persist versioned catalog descriptors and transactional composite/unique indexes. Typed queries use index ranges, intersection, projection, ordering and limits. Commit-driven subscriptions provide bounded invalidations and coherent result events. The raw key API and legacy collection handles remain available.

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

File devices hold exclusive advisory OS locks; other programs must honor them. Unix creation also syncs the parent directory. Windows requests write-through creation and attempts a directory flush; namespace durability is not guaranteed on all filesystems. The default page size is 4096 bytes. Reclaim explicitly with `db.reclaim()`; incremental collection runs with a 32-work-unit budget per dirty group. The SB02 format is incompatible with SB01 and earlier experimental tree checkpoints.

See the [typed database guide](docs/typed.md), [RFC index](docs/rfcs/README.md), [crate boundaries](docs/crates.md), [architecture](docs/rfcs/0001-architecture.md) and [current semantics](docs/reference.md), and [RFC implementation status](docs/rfc-status.md).

## Development

Rust edition 2024, minimum Rust 1.89; no default external runtime dependencies. Optional `protobuf-reflection` enables Prost reflection. Loom is a development-only dependency.

```sh
cargo run -p calamus-cli -- demo
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo bench -p calamus --bench workload
cargo bench -p calamus --bench scale
```

Licensed under [MIT](LICENSE).

## Release candidate and maintenance

Calamus 0.1.0-alpha.1 is an experimental candidate. See [release policy](docs/release.md), [maintenance](docs/maintenance.md), [reference integration](docs/integration.md), [extended roadmap](docs/roadmap.md) and [changelog](CHANGELOG.md). No crates.io release has been made by the candidate workflow.
