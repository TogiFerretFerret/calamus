# Calamus benchmark harness

Run `cargo bench -p calamus --bench workload` in release mode.
It reports p50/p95/p99/max latency and throughput for point lookup, a bounded
prefix query, mixed point/write transactions, durable concurrent commits,
and recovery, along with group-commit statistics and resulting file size.

Environment variables: CALAMUS_BENCH_ROWS (10000), CALAMUS_BENCH_READS (20000),
CALAMUS_BENCH_READERS (8), CALAMUS_BENCH_WRITERS (16), CALAMUS_BENCH_FILE_WRITES
(64 per writer). CI uses a reduced workload, not an SLA gate.

The point and prefix measurements use a memory-backed tree with a warmed
cache; a dataset larger than the page cache is not necessarily entirely
resident. Mixed measurements include transaction acquisition and commit.
Durable commit timing excludes overlay construction and uses synchronized
writers to exercise batching. Report storage hardware, OS, CPU, cache size,
dataset and concurrency when interpreting results.

The RFC's 1M-record, 64-reader, 16-writer and 1000-subscription targets are
not certified by this harness. No current performance claim is implied by
the existence of a benchmark.

## RFC-scale workload

Run `cargo bench -p calamus --bench scale`. Defaults: 1,000,000 file-backed
records loaded by sorted bulk build, 64 concurrent readers, 16 independent
writers, 1,000 point subscriptions, 16 synchronized rounds. Measures bounded
raw indexed prefix query and point lookup under concurrent durable mutations,
commit latency, fanout delivery (sequential drain), file size and recovery.
Scale workflow runs on Linux. This workload is not a full typed Talon query
benchmark or proof of warm-cache SLA. Environment overrides: CALAMUS_SCALE_ROWS,
CALAMUS_SCALE_READERS, CALAMUS_SCALE_WRITERS, CALAMUS_SCALE_SUBSCRIPTIONS,
CALAMUS_SCALE_ROUNDS.

### Optimization measurements (Linux CI, 2026-12-14)

All runs use the same scale harness (1M rows, 64 readers, 16 writers, 1000
subscriptions, 16 rounds, four available CPUs). Separate hosted runners
are not controlled hardware-isolated repetitions.

| Run | Query p99 | Point p50 | Commit p99 | Recovery |
|---|---:|---:|---:|---:|
| Baseline 49417670644 | 5296.15 us | 1232.21 us | 11337.43 us | 7.062 s |
| Cache/CRC/I/O 49419271896 | 78.74 us | 0.79 us | 16665.99 us | 1.797 s |
| Shared recovery validation 49419379704 | 93.51 us | 0.93 us | 21584.01 us | 0.224 s |
| Segmented feed 49419456949 | 53.21 us | 0.70 us | 4252.58 us | 0.191 s |
| Delta staging 49419552992 | 209.28 us | 1.22 us | 5583.32 us | 0.291 s |

The raw workload now meets both original latency targets in the optimized
runs. It does not benchmark large typed joins or incremental view staging,
and is not production certification. The small raw prefix query benefits
from a hot repeated range and shared decoded nodes.
