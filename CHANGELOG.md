# Changelog

## 0.1.0-alpha.1 (candidate)

- Persistent copy-on-write B+ tree with checksummed pages and alternating roots.
- Default serializable OCC, experimental MVSG and adaptive grouped durability.
- Typed collections, migrations, composite and unique secondary indexes.
- Typed predicates, index-only projections, statistics, multiway planning,
  streaming projections and joins, external sorting.
- Durable logical change history and incremental reactive views.
- Snapshot-consistent compact backup, integrity diagnostics, index audits,
  immutable external blobs, transaction-safe checkpoints and outbox.
- Optional Prost reflection and independent pinned LMSpec integration.
- Linux scale workload, external engine comparisons, bounded verification,
  fuzzing, Miri and process-crash tests.

Known limitations: docs/roadmap.md and docs/release.md.
