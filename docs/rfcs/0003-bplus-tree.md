# RFC 0003 — page-backed COW B+ tree (draft 0.3)

The tree uses Pager over PageDevice, default 4096 bytes (128–65536 accepted by the low-level tree). New page kinds 20 (leaf), 21 (internal), 22 (overflow), 23 (superblock), and 24 (auxiliary metadata) replace the original packed tree format. No migration is provided. The existing 32-byte checksummed envelope carries physical ID and allocation epoch for data pages; superblocks instead use the logical commit generation.

## Nodes

Node payload begins with little-endian u16 level and u16 entry count, followed by a u16 offset for each slot. Slots are contiguous, increasing and cover the payload exactly. Records start with u16 prefix length and u16 suffix length. Each key is front-coded against the immediately preceding key, with the first key a restart. Leaf records next contain a u32 length and the key suffix, then the inline value or an overflow head ID (u64). The high bit of length indicates overflow. Branch records contain a u64 child page ID followed by the key suffix. Branch keys are exact child minimum keys. Values exist only in leaves.

Inline entries including framing and slot directory must fit floor((payload capacity - 4)/3), conservatively bounding split costs. Keys must fit both branch entries and their selected leaf representation. Values up to 64 MiB may use overflow chains; keys remain inline. On default pages the longest key in an overflow record is 1335 bytes. An overflow page contains a u64 next-page ID (zero terminates) and a chunk of value bytes. All non-tail chunks fill the available payload. Decoding validates lengths, type, termination and cycles. Overflow chains are immutable and shared by snapshots.

Lookup binary-searches decoded keys. Insert path-copies and splits by actual encoded size, accounting for prefix restart overhead. Delete removes empty nodes, merges or repartitions adjacent underfull siblings and collapses unary roots. Strict minimum byte occupancy is not promised. Cursor traversal uses a parent stack, without leaf links.

## Pager and reclamation

The pager defaults to a 128-page CLOCK cache (configurable through Pager::with_cache; zero disables it). A cache hit returns previously validated content; writes invalidate the physical ID before I/O. The cache lock currently covers physical reads/writes.

Tree handles retain an Arc root pin with an allocation epoch; cursors and transactions retain tree handles. Mutations, publication and reclamation serialize through a per-store gate. Readers of pinned roots do not take that gate. Reclamation explicitly marks the reachable node and overflow pages of all live root pins and both valid superblocks, validates tree ordering and counts for durable roots, and reconstructs a coalesced free-extent map from the sorted protected page IDs. Only unmarked physical IDs are reused. Data-page generations are monotonic allocation epochs rather than page IDs. Old external checkpoint values are not pins and are unsafe after reclamation. The sweep avoids enumerating unused physical addresses; cost is dominated by reachable graph traversals and ordered-set operations. The free-extent checkpoint is persisted alongside the feed and checked against reconstructed reachability on recovery. Incremental collection fixes a physical allocation frontier and advances by a configurable number of marking tasks or sweep gaps, appending all new pages while the cycle is in progress. It is a work-unit budget, not a hard real-time deadline. Recovery also checks reachable page IDs and allocation epochs against each checkpoint. Root pins and both recovery roots must be protected even when one is older than the oldest active transaction.

## Durable publication

Pages 0 and 1 are reserved superblocks. SB02 contains a 56-byte metadata payload with explicit slot, root ID, record count, next page, next allocation epoch, auxiliary metadata head and length. Physical slots alternate independently of logical generation. See [RFC 0007](0007-publication.md) for publication and allocator/feed metadata encoding.

Recovery validates both roots and metadata chains, reconstructs reusable pages, and validates the latest persisted free-extent checkpoint. Unpublished pages can be reused safely. A malformed/torn superblock is ignored; a valid superblock referring to corrupt data fails closed. File devices hold exclusive advisory OS locks. Unix file creation requires a successful parent directory flush; Windows requests write-through and attempts a directory flush. Physical power-loss and universal Windows namespace durability are not proven.

Database transactions use commit-order serializable OCC with logical overlays and read/write/range conflict validation (RFC 0005). File commits now use durable tree publication; default memory databases remain volatile. No stable disk format compatibility is promised.
