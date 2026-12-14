# Volatile reference implementation

This is a working model for API development and correctness tests, not the production storage engine.

- Tree snapshots share an ordered map through Arc. The first mutation of a shared map copies it in full.
- Transactions obtain a snapshot under the database mutex. Dirty commits validate the original generation against the current generation and publish atomically under the same mutex. Read-only transactions serialize at acquisition. Stale writers conflict regardless of keys; dropping a transaction aborts. No disk durability, cross-process coordination, graph validation or persistent MVCC.
- Catalog identities are local to a registry instance; consumers must use a single consistent registry for a shared keyspace. Catalog deletion does not delete records. Collection handles prepend fixed-width collection IDs and delegate value encoding to a codec.
- Schema validation checks metadata consistency, not stored values or unique index constraints. Derive provides a name for non-generic structs; it assumes the facade is accessible as calamus. Protobuf wire types 0, 1, 2 and 5 are supported; groups and generated schemas are not.
- Query planning recognizes key equality and prefix predicates, including conjunctions. All plans retain the residual filter. Results are sorted by raw encoded key and limits apply after filtering. No secondary indexes, joins, aggregation or textual query language.
- Polling subscriptions re-execute on generation changes and return insert/delete/update differences by unique key. Intermediate commits can be coalesced, including changes that cancel out. No background threads, automatic push or per-commit change log.
- File devices, page framing, allocation, pin accounting and the pager remain separate experimental modules. No transaction may claim persistence from those modules alone.

The reference path should be used as a differential oracle for production storage, transaction histories and query semantics.
