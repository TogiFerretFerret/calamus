# Extended milestone audit

| Milestone | Candidate implementation | Remaining |
| --- | --- | --- |
| M10 | Independent staggered history oracle; long fuzz workflow; existing crash, Miri and compaction checks | Full engine Loom/formal certification, physical power loss, persistent fast recovery |
| M11 | SQLite/redb/heed adapters; typed concurrent workload; page counters, engine-cache-clear runs, opt-in p99 gate | Controlled repetitions, sustained memory pressure, physical I/O amplification |
| M12 | Sampled stats, covering projections, bounded left-deep DP joins, streaming joins, external sort | Arbitrary bushy planning, selectivity, hard allocator budgets |
| M13 | Interval dispatch, registration bounds, common-key multiway views, incremental aggregates, ordered splice deltas | General incremental join graph, avoid full visible result materialization |
| M14 | Online compact backup, index audit/rebuild, immutable blobs, metrics and CLI | Windows positional I/O, in-place compaction, stable migration policy |
| M15 | Atomic import/checkpoint/outbox, pinned generated LMSpec adapter, synthetic replay | Actual Talon explicitly excluded; broader real replay |
| M16 | Alpha version and metadata, documentation and packaging workflow | Stable API/format, registry ownership and publication |

The candidate is not production-certified. See CI for actual verification.
