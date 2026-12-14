# RFC 0009 — managed schema, catalog and codecs

Managed keys reserve FF 43 4C 4D 01, then kind byte:
0 catalog descriptor, 1 primary record, 2 secondary index.
All append the escaped collection name; index keys append escaped index
name, then tuple and optional encoded primary ID. Primary record keys
append raw ID. Index values are raw primary IDs. Raw transaction callers
cannot write this namespace through put/delete/apply_batch; the explicitly internal managed batch and low-level tree remain trust boundaries. Legacy Collection is a separate unchecked API.

CAT1 descriptor: magic, version u64 LE, collection name and codec ID
(length-prefixed UTF-8 u32 LE), field count and fields (name, kind byte
0–5, nullable byte), index count and indexes (name, uniqueness byte,
field count and field names). All counts u32 LE. Validate metadata,
nonempty names, field references, unique index names and no duplicates.
A handle requires exact descriptor equality; open additionally checks
record field layout and supplied codec identity.

Named nongeneric record derive emits descriptors, scalar extraction,
and typed field_NAME references. Supported scalars: bool, u8/u16/u32/u64, i8/i16/i32/i64, f64, String, Vec<u8>, Option thereof. #[calamus(nested)] flattens named nested records with dot-qualified paths and typed field composition; #[calamus(skip)] leaves opaque data to the codec. Record codec owns bytes;
codec ID is caller-declared, and must uniquely identify compatible
encoding. GeneratedMessage adapts generated types or wrappers without
depending on a particular Protobuf runtime. Unknown-field retention
depends on codec/runtime.

Put/delete validates fields, reads old record and unique index ownership,
and atomically stages primary and secondary mutations. Unique nulls
compare equal (one owner per complete tuple). A conflicting write cannot
commit against another owner. Rebuild indexes atomically from tracked
record/index ranges and increment schema version. Stale handles fail.
Explicit record/codec migration transforms old records, replaces the descriptor and rebuilds indexes in one overlay. Optional nested records, collection drop and stronger low-level trust-boundary enforcement remain open.

Optional nested records use #[calamus(optional_nested)] and flatten nullable
child paths. Additional scalar tags: u128 7, i128 8, UUID 9, timestamp 10,
enum number 11; catalog field kinds 6–10 respectively. u128 is big endian;
i128 flips the sign bit; UUID uses its raw 16 bytes; timestamps are signed
Unix microseconds; enum numbers use signed i64 encoding. f32 converts to f64.
The opt-in protobuf-reflection feature uses Prost descriptor reflection,
flattens singular nested fields (depth eight), preserves unknown wire fields
in DynamicMessage and skips repeated/map fields for indexing.
