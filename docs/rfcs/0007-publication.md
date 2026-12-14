# RFC 0007 — grouped durable publication (draft)

A caller-led FIFO queue admits up to 32 requests per physical group.
Durable groups wait 40–280 microseconds (requested delay, not a real-time
bound) depending on the preceding group size, skipping the delay when the
queue is already full. One leader stages each accepted transaction
against preceding staged changes and rebases its overlay. A single
superblock publication advances through a contiguous sequence of logical
generations. Conflicting requests are rejected individually; no accepted
request is acknowledged before durable publication. On ambiguous flush
failure the store is frozen until recovery.

The snapshot/history mutex is released before COW materialization and
flushes. New readers may acquire the previous root while a group is being
built. Publishing the final in-memory root and feed is atomic under that
mutex. History records and retained change batches share Arc allocations
between staging and published state; the version index is still cloned.

SB02 superblocks are selected by explicit alternating slot, not logical
generation parity. SB01 is not supported (pre-alpha format break). The
56-byte metadata payload adds a root and length for a checksummed MD01 or MD02 auxiliary chain. MD01 stores the inline feed;
MD02 stores up to 256 ordered (generation, head, length) immutable feed
segment descriptors and the CF01 prefix. Both include up to 65536 free extents. Metadata chains are append-only
during publication and are protected by both superblocks. Recovery validates
both roots, manifests and referenced segment chains, reconstructs safe free space from
reachability (memoizing immutable shared subtrees), then verifies that the newest persisted free extents are a
subset of reconstructed free space. The allocator metadata is a durable
checkpoint/hint, not an unchecked authoritative map.

The logical feed preserves per-transaction generations, before/after
values and a retention floor across reopen. It remains bounded to 256
batches / approximately 8 MiB accounted payload. A batch exceeding retention
invalidates prior cursors. Commit-driven subscriptions consume the feed. Publication reuses exact-match
retained segments from the previous manifest and writes only new or changed
segments plus the new manifest. Both selectable superblocks protect all
referenced segment pages. MD01 remains readable; older binaries that do not
recognize MD02 cannot safely open new databases. Small segments may waste
page space; packing and incremental encoding remain follow-ups.

Windows file creation requests FILE_FLAG_WRITE_THROUGH and attempts a
parent directory flush; the explicit namespace-status API exposes whether
the flush request succeeded. The Windows API does not establish a portable
power-loss guarantee for directory entries across filesystems. Unix
creation requires successful parent directory sync. Existing-file commit
durability assumes a correct OS/device flush implementation, no corruption
of previously synced pages, and exclusive ownership.

See tests for torn unpublished data, torn auxiliary pages, before/after
data and metadata flush, torn alternate slot, and a complete superblock
persisted before an I/O error. The matrix is a simulation, not exhaustive
physical power-loss testing.
