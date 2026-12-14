# RFC 0001 implementation status

Status refers to implementation coverage, not certification or measured performance.

| Area | Current baseline | Remaining |
| --- | --- | --- |
| Pure Rust, embedded, MIT | Implemented, 21 crates, no external dependencies | Publishing, API stability |
| Storage tree | COW B+ tree, encoded slots, front-coded keys, overflow values, snapshot cursors | Strict occupancy analysis, overflow keys, page format stability, bulk build, benchmarks |
| Pager / I/O | CRC32C, file and memory devices, bounded CLOCK cache | Native concurrent positional and batched I/O, cache contention and metrics, faster checksums, fault coverage |
| Allocation | Root/epoch-aware marking, coalesced extent reuse, recovery rebuild | Persistent free-space metadata, latency-bounded reclamation, retention metrics |
| Durability | Alternating superblocks, two flushes, bounded checkpoint validation, advisory file lock, Unix directory sync, ambiguous outcome freeze | Windows directory durability, broader crash matrix, group commit, persistent change feeds, multi-root catalog |
| Transactions | Multi-reader snapshots, logical overlays, point/range/write validation, commit-order serializable OCC, rebasing, history pruning, diagnostic dependency edges, bounded volatile change feed | Full experimental MVSG, adaptive group commit, broader exhaustive histories, persistent change feeds |
| Record schema | Name derive, schema metadata, codecs, manual collection namespaces | Transactional durable catalog, typed fields/derive, indexes and uniqueness, migrations, more scalar encodings |
| Protobuf | Schema-less wire codec | Generated message integration, typed schema field extraction, unknown-field policy |
| Query engine | Raw key/value IR, point/prefix/full scan, filters and limits | Typed DSL, range/composite index selection, projection, sort/top-k, distinct, joins, aggregation, optimizer and execution memory bounds |
| Reactivity | Poll and diff over committed snapshots | Atomic push subscriptions, dependency tracking, bounded queues, coalescing/reset protocol, logical change feeds, incremental maintenance |
| Talon | No dependency | Actual integration, sync import/checkpoint, outbox, schema and workload replay |
| Verification | Unit, differential, cross-platform CI, initial crash tests | Fuzz, Loom/Miri, exhaustive interleavings and crash injection, golden formats, benchmark suite |
| Performance | Targets only | Warm-cache indexed p99 <3 ms, point p50 <100 us, 64+ readers, 16+ writers, 1M+ records, 1000+ subscriptions; measure and optimize |

Deferred/open architectural choices include formal verification of the commit-order strict-serializability contract, final page format, encryption at rest, external blobs, textual query language, packaging, and exact benchmark workload definitions.
