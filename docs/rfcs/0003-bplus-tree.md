# RFC 0003 — page-backed COW B+ tree (draft 0.2)

The tree uses Pager over PageDevice, default 4096 bytes (128–65536 accepted by the low-level tree). New page kinds 20 (leaf), 21 (internal), 22 (overflow), and 23 (superblock) replace the original packed tree format. No migration is provided. The existing 32-byte checksummed envelope carries physical ID and allocation epoch for data pages; superblocks instead use the logical commit generation.

## Nodes

Node payload begins with little-endian u16 level and u16 entry count, followed by a u16 offset for each slot. Slots are contiguous, increasing and cover the payload exactly. Records start with u16 prefix length and u16 suffix length. Each key is front-coded against the immediately preceding key, with the first key a restart. Leaf records next contain a u32 length and the key suffix, then the inline value or an overflow head ID (u64). The high bit of length indicates overflow. Branch records contain a u64 child page ID followed by the key suffix. Branch keys are exact child minimum keys. Values exist only in leaves.

Inline entries including framing and slot directory must fit floor((payload capacity - 4)/3), conservatively bounding split costs. Keys must fit both branch entries and their selected leaf representation. Values up to 64 MiB may use overflow chains; keys remain inline. On default pages the longest key in an overflow record is 1335 bytes. An overflow page contains a u64 next-page ID (zero terminates) and a chunk of value bytes. All non-tail chunks fill the available payload. Decoding validates lengths, type, termination and cycles. Overflow chains are immutable and shared by snapshots.

Lookup binary-searches decoded keys. Insert path-copies and splits by actual encoded size, accounting for prefix restart overhead. Delete removes empty nodes, merges or repartitions adjacent underfull siblings and collapses unary roots. Strict minimum byte occupancy is not promised. Cursor traversal uses a parent stack, without leaf links.

## Pager and reclamation

The pager defaults to a 128-page CLOCK cache (configurable through Pager::with_cache; zero disables it). A cache hit returns previously validated content; writes invalidate the physical ID before I/O. The cache lock currently covers physical reads/writes.

Tree handles retain an Arc root pin with an allocation epoch; cursors and transactions retain tree handles. Mutations, publication and reclamation serialize through a per-store gate. Readers of pinned roots do not take that gate. Reclamation explicitly marks the reachable node and overflow pages of all live root pins and both valid superblocks, validates tree ordering and counts for durable roots, and reconstructs a free-page set. Only unmarked physical IDs are reused. Data-page generations are monotonic allocation epochs rather than page IDs. Old external checkpoint values are not pins and are unsafe after reclamation. The sweep is O(high-water address space plus reachable graph traversals), using an in-memory ordered free set, not the planned persistent extent tree. Root pins and both recovery roots must be protected even when one is older than the oldest active transaction.

## Durable publication

Pages 0 and 1 are reserved superblocks. A 40-byte metadata payload contains SB01 magic, reserved u32 zero, root ID (zero for empty), record count, next physical page address, next allocation epoch. Header generation determines slot parity. Logical commits write data pages to unused IDs, flush data, write the alternate superblock, flush again, then publish the root in memory and acknowledge. Failed publication is conservatively ambiguous: the store rejects further mutations, reclamation and database snapshot acquisition until reopened. Existing pinned snapshots remain readable.

Recovery selects the greatest valid superblock generation, verifies metadata and reachable trees (including the fallback root), and reconstructs reusable pages. A malformed/torn metadata slot is ignored; a valid metadata slot pointing at corrupt data fails closed. Unpublished tail pages can be overwritten on subsequent allocation. A partial final physical page is permitted when opening a file; reads of truncated pages fail. Create-file refuses an existing path and open-file refuses a missing path. The caller guarantees exclusive file ownership, and crash durability assumes truthful sync_all and previously synced pages not damaged by later writes. Directory-entry durability for newly created files, process locking, exhaustive fault testing, persistent allocator metadata, group commit and production performance remain open.

Database transactions retain coarse generation OCC. File commits now use durable tree publication; default memory databases remain volatile. No stable disk format compatibility is promised.
