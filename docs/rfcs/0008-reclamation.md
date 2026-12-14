# RFC 0008 — allocation and reclamation

A page ID is physical; an allocation epoch increases for each write.
Immutable root handles and both selectable superblocks protect every
reachable page, including overflow and auxiliary chains. External bare
checkpoints are not pins. Reuse requires proof of nonreachability.

Full collection marks all protected roots and validates durable bounds,
then derives sorted coalesced free extents. Incremental collection captures
roots and a frontier under the store gate. New allocations append while
the cycle is active; subsequent roots can only share previously protected
pages below the frontier. Each step processes at most its budget of
marking tasks or sweep gaps. The new extent map is installed only after
completion. A dirty group advances 32 units. The budget does not bound
root capture, allocation, lock wait or physical I/O latency.

MD01 persists up to 65536 free extents as a checked recovery hint.
Recovery independently reconstructs reachability and rejects advertised
free extents overlapping protected roots. Persistent authoritative free
space, incremental metadata allocation and bounded wall-clock latency
remain engineering follow-ups.
