# Current database semantics

The database uses the first page-backed storage implementation. The default database is volatile; file-backed databases use alternating-superblock publication.

- Tree snapshots share a page store and hold immutable root IDs. Writes copy the affected leaf and ancestor pages, splitting or rebalancing as needed. See [B+ tree specification](rfcs/0003-bplus-tree.md).
- Transactions obtain a snapshot under the database mutex. Dirty commits validate the original generation against the current generation and publish atomically under the same mutex. Read-only transactions serialize at acquisition. Stale writers conflict regardless of keys; dropping a transaction aborts. File commits flush data, write the alternate superblock, and flush metadata before acknowledging. Ambiguous publication freezes the store until reopen. No cross-process locking, group commit, graph validation or persistent logical MVCC history.
- Catalog identities are local to a registry instance; consumers must use a single consistent registry for a shared keyspace. Catalog deletion does not delete records. Collection handles prepend fixed-width collection IDs and delegate value encoding to a codec.
- Schema validation checks metadata consistency, not stored values or unique index constraints. Derive provides a name for non-generic structs; it assumes the facade is accessible as calamus. Protobuf wire types 0, 1, 2 and 5 are supported; groups and generated schemas are not.
- Query planning recognizes key equality and prefix predicates, including conjunctions. All plans retain the residual filter. Results are sorted by raw encoded key and limits apply after filtering. No secondary indexes, joins, aggregation or textual query language.
- Polling subscriptions re-execute on generation changes and return insert/delete/update differences by unique key. Intermediate commits can be coalesced, including changes that cancel out. No background threads, automatic push or per-commit change log.
- File devices, page framing and the pager are used by the tree. The database defaults to memory pages. File databases can be created and reopened explicitly. Reclamation marks live snapshot roots and both recovery roots, including overflow chains, then reuses only unreachable pages. It is explicit, not automatic. The cache is bounded and invalidated on page writes. Tree and query APIs return storage errors.

The standard library BTreeMap is retained as a differential test oracle.
