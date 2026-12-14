# RFC 0001 implementation status

Status refers to implementation coverage, not certification or measured performance.

| Area | Current baseline | Remaining |
| --- | --- | --- |
| Pure Rust, embedded, MIT | Implemented, 21 crates, no default external runtime dependencies; optional Prost reflection; Loom dev-only | Publishing, API stability |
| Storage tree | COW B+ tree, encoded slots, front-coded keys, overflow values, snapshot cursors | Sorted bulk load implemented; strict occupancy analysis, overflow keys, stable format |
| Pager / I/O | Slicing-by-eight CRC32C, 16-way CLOCK, immutable decoded-node cache, Unix positional I/O | Windows cursor-independent I/O, batched I/O, cache metrics |
| Allocation | Root/epoch-aware marking, coalesced extent reuse, budgeted incremental collection, durable extent checkpoint, shared-subtree recovery validation | Hard wall-clock latency guarantees, efficient metadata allocation, retention metrics, persistent recovery acceleration without weakening checks |
| Durability | SB02 alternating superblocks, grouped two-flush publication, persisted feed and allocator metadata, expanded crash simulations and real-file abrupt process exits, exclusive file lock, Unix directory sync, Windows write-through + directory-flush attempt | Portable Windows namespace guarantee, physical power-loss testing, independent physical catalog roots (logical namespaces implemented) |
| Transactions | Multi-reader snapshots, logical overlays, default serializable OCC, experimental MVSG with incremental cycle rejection, adaptive group commit, bounded durable feed | Bounded abstract model and predecessor-closed compaction implemented; unbounded formal verification, lower-cost validation index, segmented feed implemented; further segment packing and write accounting |
| Record schema | Versioned durable catalog, named/nested-field derive, typed scalar descriptors, composite/unique indexes, atomic index rebuild and explicit record/codec migration | Optional nested records and extended scalars implemented; low-level trust-boundary enforcement |
| Protobuf | Wire codec, generated-message adapter, optional Prost descriptor reflection and unknown-field fixture | Additional runtime adapters, repeated/map indexing |
| Query engine | Typed DSL and predicate IR, composite range planning/intersection, projection, sort/top-k, distinct, composable relational plans, materialized joins/aggregation, persistent-index nested-loop join, streaming primary-key projections, row/byte accounting, two-collection join selection | Multiway cost optimizer, streaming joins/sorts, hard allocator memory ceiling |
| Reactivity | Commit-driven subscriptions, atomic snapshot registration, point/prefix/range invalidation, coalescing mailbox, reset, incremental unlimited raw queries, typed projection replacement, indexed point/prefix dependencies, field prefilter, incremental typed equijoin/group/top-k views, delta undo journal | Interval-tree range dispatch, incremental aggregate state within a touched group, view-scale benchmarks |
| Talon | No dependency | Actual integration, sync import/checkpoint, outbox, schema and workload replay |
| Verification | Unit, differential, cross-platform CI, expanded crash tests, Loom synchronization models, exhaustive small serial histories, abstract OCC model, graph compaction model, fuzz/Miri workflows, golden page fixture | Full-engine Loom instrumentation, longer fuzz campaigns, physical power-loss tests, broader golden formats |
| Performance | Benchmark harness, CI smoke measurements, dedicated million-record scale workflow, coordinator lock released during I/O | Million-record raw workload meets both latency targets in multiple optimized Linux runs; typed workloads, repeated controlled runs and production certification remain |

M0 draft contracts are indexed in docs/rfcs/README.md. OCC strict serializability is the intended default contract; the MVSG alternative remains experimental. Disk formats are explicitly versioned but not stable. Encryption at rest, external blobs, textual query language and publishing remain deferred. Exact scale benchmark workload definitions and formal verification remain open.
