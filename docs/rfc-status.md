# RFC 0001 implementation status

Status refers to implementation coverage, not certification or measured performance.

| Area | Current baseline | Remaining |
| --- | --- | --- |
| Pure Rust, embedded, MIT | Implemented, 21 crates, no external runtime dependencies; Loom dev-only | Publishing, API stability |
| Storage tree | COW B+ tree, encoded slots, front-coded keys, overflow values, snapshot cursors | Strict occupancy analysis, overflow keys, page format stability, bulk build, benchmarks |
| Pager / I/O | CRC32C, file and memory devices, bounded CLOCK cache | Native concurrent positional and batched I/O, cache contention and metrics, faster checksums, fault coverage |
| Allocation | Root/epoch-aware marking, coalesced extent reuse, budgeted incremental collection, durable extent checkpoint | Hard wall-clock latency guarantees, efficient metadata allocation, retention metrics, faster recovery |
| Durability | SB02 alternating superblocks, grouped two-flush publication, persisted feed and allocator metadata, expanded crash simulations, exclusive file lock, Unix directory sync, Windows write-through + directory-flush attempt | Portable Windows namespace guarantee, physical power-loss testing, multi-root catalog |
| Transactions | Multi-reader snapshots, logical overlays, default serializable OCC, experimental MVSG with incremental cycle rejection, adaptive group commit, bounded durable feed | Formal verification, MVSG history compaction, lower-cost validation index, streaming feed storage |
| Record schema | Name derive, schema metadata, codecs, manual collection namespaces | Transactional durable catalog, typed fields/derive, indexes and uniqueness, migrations, more scalar encodings |
| Protobuf | Schema-less wire codec | Generated message integration, typed schema field extraction, unknown-field policy |
| Query engine | Raw key/value IR, point/prefix/full scan, filters and limits | Typed DSL, range/composite index selection, projection, sort/top-k, distinct, joins, aggregation, optimizer and execution memory bounds |
| Reactivity | Poll and diff over committed snapshots | Atomic push subscriptions, dependency tracking, bounded queues, coalescing/reset protocol, logical change feeds, incremental maintenance |
| Talon | No dependency | Actual integration, sync import/checkpoint, outbox, schema and workload replay |
| Verification | Unit, differential, cross-platform CI, expanded crash tests, Loom synchronization models, exhaustive small serial histories | Full-engine Loom instrumentation, fuzz/Miri, larger histories, physical power-loss tests, golden formats |
| Performance | Benchmark harness and CI smoke measurements, coordinator lock released during I/O | Warm-cache indexed p99 <3 ms, point p50 <100 us, 64+ readers, 16+ writers, 1M+ records, 1000+ subscriptions; measure and optimize |

Deferred/open architectural choices include formal verification of the commit-order strict-serializability contract, final page format, encryption at rest, external blobs, textual query language, packaging, and exact benchmark workload definitions.
