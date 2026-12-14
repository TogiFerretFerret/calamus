# Workspace boundaries

The 21 crates are bootstrapped; presence is not a claim of feature completeness.
All dependencies below are internal and provisional. No core crate depends on Talon.

| Crate | Direct dependencies |
| --- | --- |
| `calamus` | `calamus-types`, `calamus-key`, `calamus-format`, `calamus-io`, `calamus-alloc`, `calamus-pager`, `calamus-mvcc`, `calamus-graph` |
| `calamus-types` | None |
| `calamus-format` | `calamus-types` |
| `calamus-io` | `calamus-types` |
| `calamus-pager` | `calamus-types`, `calamus-format`, `calamus-io`, `calamus-alloc`, `calamus-mvcc` |
| `calamus-alloc` | `calamus-types` |
| `calamus-tree` | `calamus-types`, `calamus-key`, `calamus-pager` |
| `calamus-key` | None |
| `calamus-mvcc` | `calamus-types` |
| `calamus-graph` | None |
| `calamus-txn` | `calamus-types`, `calamus-mvcc`, `calamus-graph`, `calamus-tree` |
| `calamus-catalog` | `calamus-types`, `calamus-tree` |
| `calamus-schema` | `calamus-types`, `calamus-key`, `calamus-codec` |
| `calamus-codec` | None |
| `calamus-expr` | `calamus-schema` |
| `calamus-plan` | `calamus-expr`, `calamus-catalog`, `calamus-schema` |
| `calamus-exec` | `calamus-plan`, `calamus-txn`, `calamus-tree` |
| `calamus-reactive` | `calamus-types`, `calamus-exec`, `calamus-txn`, `calamus-graph` |
| `calamus-derive` | None |
| `calamus-proto` | `calamus-codec` |
| `calamus-cli` | `calamus` |

The derive crate is a proc-macro scaffold. The Protobuf adapter has no codec implementation yet. The facade currently exports only implemented primitives; future integration edges will be added as APIs stabilize.
