# RFC 0005 — commit-order serializable OCC (draft)

This is the conservative correctness baseline for the production transaction engine, not the proposed full MVSG scheduler.

## Model

Begin acquires the coordinator mutex, captures the immutable root and logical generation, and registers a generation pin before releasing the mutex. A transaction owns a sorted logical overlay of puts and tombstones; no new tree pages are allocated until commit. Point lookups read the overlay first, then the captured root. All point reads, including absent keys and reads implicit in returning previous values from put/delete, are recorded. Range reads register their entire half-open interval, with unbounded endpoints supported. Prefix queries translate to an interval. Transaction-aware query execution records the access predicate before residual filtering and limits.

Dirty commit in the caller-led group coordinator (RFC 0007):

1. Check store health.
2. Reject any write key, point-read key, or key in a read interval whose latest committed write generation is newer than the transaction base. This also catches deletes, missing-key insertions and ABA changes.
3. Clone the latest root and apply the sorted overlay. Failed page writes leave the prior root unchanged.
4. For durable storage, publish the group's final root and per-transaction feed under the alternating superblock, and await both flushes. Ambiguous failures freeze the store.
5. Publish the new root, index committed key versions, append the logical change batch, and release the pin.

Read-only commits return the captured generation. Aborts release the pin and discard the overlay.

## Correctness argument and assumptions

Order dirty transactions by successful publication and read-only transactions at acquisition. A successful dirty transaction's recorded point values and range membership cannot have changed due to any intervening commit, because all relevant key mutations are checked, including changes that reverted. Its writes also cannot overwrite a newer version. Reapplying the overlay to the latest root is therefore equivalent to serial execution at publication. Read-only transactions observe a single root. The chosen order respects nonoverlapping invocation/response intervals for transactions on a single Database instance. This is a strict-serializability design argument under complete read tracking, exclusive store ownership and successful commits; it is not a formal proof or certification. Independent stale writers can commit. Cyclic write skew is rejected by validation, sometimes conservatively even where another serial order would work.

The version index is an ordered map from key to latest mutation generation; deleted keys remain as validation tombstones. Commit history is pruned through the oldest active transaction's base (or the current generation when no transaction is active). Acquisition and pruning share the coordinator mutex. Detached read-only snapshot handles protect physical roots independently, but need no conflict history. Read ranges and version keys are ordered; interval queries can still scan many changed keys. Materialized range results are currently unbounded.

Diagnostic dependency edges among retained committed writers classify write-read, read-write and write-write conflicts in forward commit order. They are not a complete MVSG (read-only nodes and pruned history are omitted, edges may be conservative). The separate experimental MVSG scheduler is specified in RFC 0006; the default OCC diagnostics remain forward commit-order only.

## Change feed

The in-process pull feed contains up to 256 committed batches or approximately 8 MiB of accounted payload, whichever limit is reached first. Oversized batches invalidate previous cursors. Changes contain key, before and after values; no-op writes may produce an empty batch. Consumers behind the retention floor receive ResetRequired. File databases persist the feed and retention floor atomically with data; reopening restores retained batches. Memory devices remain volatile. The feed is not a push subscription.

## Storage

The coordinator serializes durable commits, not transaction lifetimes or reads. A caller-led adaptive group queue releases the snapshot lock during materialization and flushing. Budgeted reclamation advances before each dirty group. No cross-process shared transaction coordination. File devices take exclusive advisory OS locks.
