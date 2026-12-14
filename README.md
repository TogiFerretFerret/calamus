# Calamus

A pure-Rust, embedded, transactional, reactive database engine from Hawk².

Calamus targets local-first applications, with Talon as its first intended consumer. It is independent of Talon and its application schema.

## Status

Pre-alpha; not a usable database yet. Do not store irreplaceable data. Formats and APIs are unstable, and performance targets are unmeasured.

The 21-crate workspace is bootstrapped. See [crate boundaries](docs/crates.md) and [architecture](docs/rfcs/0001-architecture.md).

Implemented foundations: identifiers, ordered key primitives, experimental page envelopes, page devices, extent allocation, snapshot pins, directed graph primitives and a provisional pager. Higher-level database crates are scaffolds.

## Development

Rust edition 2024; no external dependencies yet.

```sh
cargo test --workspace
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
```

Licensed under [MIT](LICENSE).
