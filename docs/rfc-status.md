# RFC 0001 implementation status

Status refers to implementation coverage, not certification or measured performance.

| Area | Current baseline | Remaining |
| --- | --- | --- |
| Pure Rust, embedded, MIT | Implemented, 21 crates, no external runtime dependencies; Loom dev-only | Publishing, API stability |
| Storage tree | COW B+ tree, encoded slots, front-coded keys, overflow values, snapshot cursors | Strict occupancy analysis, overflow keys, page format stability, bulk build, benchmarks |
| Pager / I/O | CRC32C, file and memory devices, bounded CLOCK cache | Native concurrent positional and batched I/O, cache contention and metrics, faster checksums, fault coverage |
| Allocation | Root/epoch-aware marking, coalesced extent reuse, budgeted incremental collection, durable extent checkpoint | Hard wall-clock latency guarantees, efficient metadata allocation, retention metrics, faster recovery |
| Durability | SB02 alternating superblocks, grouped two-flush publication, persisted feed and allocator metadata, expanded crash simulations, exclusive file lock, Unix directory sync, Windows write-through + directory-flush attempt | Portable Windows namespace guarantee, physical power-loss testing, independent physical catalog roots (logical namespaces implemented) |
| Transactions | Multi-reader snapshots, logical overlays, default serializable OCC, experimental MVSG with incremental cycle rejection, adaptive group commit, bounded durable feed | Formal verification, MVSG history compaction, lower-cost validation index, streaming feed storage |
| Record schema | Versioned durable catalog, named-field derive, typed scalar descriptors, composite/unique indexes, atomic index rebuild and explicit record/codec migration | Automatic nested field derivation, richer scalar types, enforce managed/raw namespace separation |
| Protobuf | Wire codec plus generated-message adapter trait | Automatic runtime-specific generated field extraction, unknown-field policy tests |
| Query engine | Typed DSL and predicate IR, composite range planning/intersection, projection, sort/top-k, distinct, composable relational plans, materialized joins/aggregation, persistent-index nested-loop join, row budgets | Integrated cross-collection optimizer, byte budgets, cost estimates, streaming operators |
| Reactivity | Commit-driven subscriptions, atomic snapshot registration, point/prefix/range invalidation, coalescing mailbox, reset, incremental unlimited raw queries, typed projection replacement, indexed point/prefix dependencies and field-level prefilter | Interval-tree range dispatch, incremental typed joins/aggregates/top-k, fanout benchmarks |
| Talon | No dependency | Actual integration, sync import/checkpoint, outbox, schema and workload replay |
| Verification | Unit, differential, cross-platform CI, expanded crash tests, Loom synchronization models, exhaustive small serial histories | Full-engine Loom instrumentation, fuzz/Miri, larger histories, physical power-loss tests, golden formats |
| Performance | Benchmark harness and CI smoke measurements, coordinator lock released during I/O | Warm-cache indexed p99 <3 ms, point p50 <100 us, 64+ readers, 16+ writers, 1M+ records, 1000+ subscriptions; measure and optimize |

M0 draft contracts are indexed in docs/rfcs/README.md. OCC strict serializability is the intended default contract; the MVSG alternative remains experimental. Disk formats are explicitly versioned but not stable. Encryption at rest, external blobs, textual query language and publishing remain deferred. Exact scale benchmark workload definitions and formal verification remain open.
