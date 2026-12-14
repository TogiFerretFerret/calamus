# RFC 0013 — logical change history

CF01 stores retention floor u64 LE, batch count u32 LE, then ascending
contiguous batches (generation u64, change count u32). Changes contain
length-prefixed key, optional before, optional after (u32 length, FFFFFFFF
means absent). Changes are ordered by key; no-op changes omitted.
Generations remain distinct within a physical publication. Empty batches
are valid. Retention is 256 batches or about 8 MiB accounted payload;
oversized batches advance floor and reset older consumers.
Durable CF01 is atomically linked with SB02 via MD01. Reopen restores it;
memory devices remain volatile. changes_since(after) returns later
batches or ResetRequired; a future cursor errors. Feed describes physical
raw mutations (managed records, indexes and catalog included).
