# Calamus

A pure-Rust, embedded, transactional, reactive database engine from Hawk².

Calamus is designed for local-first applications, with Talon as its first intended consumer. It is independent of Talon and its application schema.

## Status

Pre-alpha; not a usable database yet. Do not store irreplaceable data. Formats and APIs are unstable, and performance targets are unmeasured.

## Workspace

- `calamus-types`: shared page and generation identifiers
- `calamus-key`: order-preserving key primitives
- `calamus-format`: experimental page envelope and integrity validation
- `calamus-io`: positional page-device abstraction and in-memory reference device
- `calamus`: public facade (currently experimental primitives only)

Rust edition 2024, no external runtime dependencies yet.

```sh
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

See [the architecture notes](docs/rfcs/0001-architecture.md) for the intended direction.
