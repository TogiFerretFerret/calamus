# Calamus RFC register

All documents are implementation-oriented drafts. Accepted decisions are
the architectural baseline, not claims of production readiness.

| RFC | Contract |
|---|---|
| [0001](0001-architecture.md) | System architecture |
| [0002](0002-format.md) | Physical page envelope |
| [0003](0003-bplus-tree.md) | Persistent B+ tree |
| [0004](0004-key-encoding.md) | Ordered key encoding |
| [0005](0005-transactions.md) | Default OCC and isolation |
| [0006](0006-mvsg.md) | Experimental serialization graph |
| [0007](0007-publication.md) | Durability and grouped recovery |
| [0008](0008-reclamation.md) | Allocation and reclamation |
| [0009](0009-schema.md) | Catalog, schema and codecs |
| [0010](0010-expressions.md) | Typed expression IR |
| [0011](0011-query.md) | Query planning and execution |
| [0012](0012-reactivity.md) | Dependency invalidation and events |
| [0013](0013-change-feed.md) | Logical change feed |
| [0014](0014-api.md) | Public Rust API |
| [0015](0015-verification.md) | Performance and verification |

See [implementation audit](../rfc-status.md) for actual coverage and remaining
work. See [benchmarks](../benchmarks.md) for reproducible measurements.
