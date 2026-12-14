# Calamus — architecture baseline

Hawk² Engineering · RFC 0001 · Implementation companion · Draft

This is the architecture baseline for the pre-alpha engine. Normative draft subsystem contracts are indexed in [the RFC directory](README.md). No stable format or API promise is made.

## Goals

Pure Rust, embedded in-process operation, framework-independent typed collections, concurrent readers and writers, serializable ACID transactions, typed queries, codec independence (including Protobuf), and transaction-aware live queries. Talon is a reference consumer, not a dependency.

Provisional performance goals: indexed query latency below 3 ms warm-cache p99 for bounded results under concurrent mutations; point lookup below 100 µs warm-cache p50; 64+ readers, 16+ writers, 1M+ records and 1000+ subscriptions. All require benchmarks.

## Architecture

- Storage: positional I/O, checksummed pages, generation-aware allocation, immutable committed copy-on-write B+ trees.
- Transactions: MVCC snapshots, private logical overlays, predicate tracking, coordinated commit validation and durable root publication. Compare serializable OCC against explicit multiversion serialization-graph tracking. Default commit-order OCC targets strict serializability under complete read tracking; experimental MVSG is opt-in.
- Recovery: shadow paging and alternating SB02 superblocks. Reclamation must preserve active snapshots and recovery-selectable roots. Flush ordering and crash semantics are specified in RFC 0007.
- Schema and query: CAT1 durable catalog and logical namespaces, codec-independent records, typed fields, transactional composite indexes, predicate IR and rule-based physical range plans.
- Reactivity: atomic subscription registration with the initial snapshot, committed-change dependency invalidation, bounded queues and reset signaling. Dependency graph is separate from the transaction serialization graph.
- Talon integration: atomic imports/checkpoints and local edits/outbox records. Authorization and sync policies belong to Talon.

## Implementation sequence

1. Shared types, key primitives, page envelope, I/O contract and reference device.
2. Specify physical format, durable allocation and recovery; implement pager and persistent tree.
3. Establish durable single-transaction correctness; then concurrent serializable transactions.
4. Typed collections and query execution.
5. Reactive queries, Talon integration, benchmarking and hardening.

Future crate boundaries: alloc, pager, tree, mvcc, graph, txn, catalog, schema, codec, expr, plan, exec, reactive, derive, proto and cli. All 21 crates have baseline implementations; none expose a stable API.

## Explicitly provisional decisions

The page envelope, key encodings, catalog and auxiliary metadata have explicit draft formats. No persisted-format compatibility is promised. MIT licensing is accepted. The public database API and disk format remain unstable. Baseline durable publication, recovery, fine-grained commit-order OCC, experimental MVSG, grouped publication, persistent feeds and root-aware incremental extent reclamation are implemented; managed collections, typed queries and commit-driven subscriptions are implemented at baseline; production crash safety, concurrency and performance still require verification. See ../rfc-status.md.

## Verification

Differential and property tests for trees, keys and allocators; exhaustive small transaction histories; fault injection at each publication phase; malformed page fuzzing; Linux, macOS and Windows CI. Report benchmark hardware, durability, data sizes, cache conditions and concurrency.
