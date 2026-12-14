# Workspace boundaries

The 21 crates now contain baseline implementations; none should be considered feature complete.
All dependencies below are internal and provisional. No core crate depends on Talon.

| Crate | Direct dependencies |
| --- | --- |
| `calamus` | `calamus-types`, `calamus-key`, `calamus-format`, `calamus-io`, `calamus-alloc`, `calamus-pager`, `calamus-mvcc`, `calamus-graph`, `calamus-tree`, `calamus-txn`, `calamus-catalog`, `calamus-schema`, `calamus-codec`, `calamus-expr`, `calamus-plan`, `calamus-exec`, `calamus-reactive`, `calamus-derive`, `calamus-proto` |
| `calamus-types` | None |
| `calamus-format` | `calamus-types` |
| `calamus-io` | `calamus-types` |
| `calamus-pager` | `calamus-types`, `calamus-format`, `calamus-io`, `calamus-alloc`, `calamus-mvcc` |
| `calamus-alloc` | `calamus-types` |
| `calamus-tree` | `calamus-types`, `calamus-key`, `calamus-pager`, `calamus-format`, `calamus-io`, `calamus-alloc` |
| `calamus-key` | None |
| `calamus-mvcc` | `calamus-types` |
| `calamus-graph` | None |
| `calamus-txn` | `calamus-types`, `calamus-mvcc`, `calamus-graph`, `calamus-tree`, `calamus-key` |
| `calamus-catalog` | `calamus-types`, `calamus-tree` |
| `calamus-schema` | `calamus-types`, `calamus-key`, `calamus-codec` |
| `calamus-codec` | None |
| `calamus-expr` | `calamus-schema` |
| `calamus-plan` | `calamus-expr`, `calamus-catalog`, `calamus-schema` |
| `calamus-exec` | `calamus-plan`, `calamus-txn`, `calamus-tree` |
| `calamus-reactive` | `calamus-types`, `calamus-exec`, `calamus-txn`, `calamus-graph`, `calamus-plan` |
| `calamus-derive` | None |
| `calamus-proto` | `calamus-codec` |
| `calamus-cli` | `calamus` |

The derive supports non-generic structs with name-only metadata. The Protobuf adapter implements basic schema-less wire types. The facade integrates the volatile reference database and exports the experimental storage layers.
