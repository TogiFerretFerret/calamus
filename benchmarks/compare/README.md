# Comparison harness

Run cargo run --release --manifest-path benchmarks/compare/Cargo.toml.
External dependencies exist only in this standalone benchmark workspace.
The same ascending binary keys and 96-byte values are used in each engine.
Each point/range measurement includes its normal read API acquisition;
writes use one durable transaction each. SQLite uses WAL + FULL.
Initial population is excluded; main-file size is reported, not physical
device write amplification. SQLite sidecars and engine caching policies
differ. This is not an apples-to-apples concurrency or SQL benchmark.
No results are asserted until the workflow actually executes.
