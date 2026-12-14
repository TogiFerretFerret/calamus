# Durability validation boundary

The software test suite includes stable/volatile device fault injection and
real-file abrupt child-process exits at five publication boundaries. The
latter checks the OS file path and recovery without running destructors.
It does not remove OS or device caches, and it is not a physical power-loss
test.

For an independent qualified storage-testing lab, the acceptance criteria
are: every acknowledged transaction survives; an unacknowledged group is
either entirely present or entirely absent; no reachable page is corrupt;
allocator and feed metadata agree with the selected root. Record filesystem,
storage controller, firmware, OS, cache guarantees and acknowledgment
traces. A lab must control the test hardware and use its own approved
procedures. No physical power-loss result is claimed by this repository.

Run the safe software-only coverage with:
`cargo test -p calamus-tree --test process_crash`.
