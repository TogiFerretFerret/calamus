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
