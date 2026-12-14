# RFC 0002 — physical page format

Draft. Page size defaults to 4096 bytes; low-level tree accepts 128–65536.
Pages 0 and 1 are superblocks. Other page kinds: leaf 20, branch 21,
overflow 22, auxiliary metadata 24; superblock kind 23.

The 32-byte little-endian envelope is: CLMS magic (4), version u16,
kind u16, page ID u64, generation/epoch u64, payload length u32,
CRC32C u32. CRC covers the entire page with checksum field zeroed.
Unused bytes must be zero. Decode checks magic, version, length, checksum
and padding; pager checks requested page identity and generation ceiling.
No Rust struct layout or native endianness is persisted.

Tree payloads are specified in RFC 0003, superblock and auxiliary data in
RFC 0007. Unknown formats fail closed. SB01 migration is not provided.
Golden byte fixtures and format stability are future hardening gates.
