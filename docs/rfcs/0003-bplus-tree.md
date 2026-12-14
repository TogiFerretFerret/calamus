# RFC 0003 — page-backed COW B+ tree (draft)

The tree uses Pager over a PageDevice, default 4096 bytes. Page kinds 10 (leaf) and 11 (internal). The 32-byte page envelope carries CRC32C, ID and allocation epoch (equal to the page ID; distinct from logical transaction generation).

Node payload: little-endian u16 level, u16 entry count. Leaf entries contain u32 key length, u32 value length, key and value. Internal entries contain u32 minimum-key length, u64 child ID and child minimum key. Internal children have level one less than their parent and strictly increasing minimum keys. All values live in leaves. Child IDs are smaller than their parent; pages 0 and 1 reserved. Empty root is None. Payload encoding is packed variable-length entries, not yet a slotted directory or prefix-compressed layout.

Lookup binary-searches decoded nodes. Insert rewrites only the affected path and splits by encoded byte balance. Delete removes empty nodes, merges or repartitions adjacent underfull siblings and collapses unary roots. Variable-length entries mean a strict half-full occupancy invariant is not promised. Each entry including its framing is bounded by floor((payload capacity - 4)/3); keys must also fit a branch entry. Larger values and keys return EntryTooLarge until overflow support lands.

Cursors seek by lower bound and traverse a parent stack; no leaf links. Cursor items and point operations are fallible. Root changes only on successful mutation. Errors may leave unreachable allocated pages; IDs are never reused. Checkpoint contains root ID, record count and allocation high-water mark. A caller must exclusively own the device and externally retain the high-water mark across all branches, including abandoned writes. Reopen validates root framing but is not recovery or a full integrity scan.

Memory and file devices use identical node encoding. Database transactions share a store and publish roots in memory using coarse generation validation. Flush is a page flush only. Durable superblocks, safe reclamation, overflow pages, page cache, prefix compression, and slotted pages remain follow-up work. No stable on-disk compatibility or measured performance is claimed.
