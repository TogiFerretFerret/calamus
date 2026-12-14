# RFC 0015 — verification and performance gates

Default OCC must satisfy strict serializability under complete recorded
accesses; experimental MVSG must have a serial witness for every accepted
history. Verify logical overlays, phantom reads, unique-index races,
schema rebuild races, abort visibility, commit notification registration
and reset behavior. Tree/allocator differential checks and crash-boundary
simulations are required. Loom models cover leadership and pin/publication;
full-engine instrumentation, fuzzing, Miri, golden binary fixtures and
physical power-loss testing remain required before production claims.

CI runs workspace tests and Clippy on Linux, macOS and Windows; formatting
is advisory. Linux runs a release-mode benchmark smoke workload. Report
dataset, hardware, cache state, durability, concurrency and latency
percentiles. Targets: indexed bounded query p99 <3 ms during concurrent
mutation, warm point p50 <100 us, 64 readers, 16 writers, one million
records and 1000 subscriptions. Smoke results are not certification.
Do not store irreplaceable Talon data solely in Calamus before hardening.

Additional gates: verification/occ_model.py enumerates abstract OCC states;
graph tests exhaust bounded compaction cases; hardening workflow runs Miri
and two libFuzzer targets. Golden page bytes and real-file abrupt process
exit tests are included. See docs/power-loss-testing.md for the physical
power-loss boundary; no physical result is claimed. The scale benchmark
is a separate Linux workflow at RFC cardinality and concurrency.
