# RFC 0004 — ordered keys

Raw key order is unsigned lexicographic byte order. Unsigned integers
are big endian; signed integers flip the sign bit; IEEE f64 encodings
invert negative bit patterns and flip the positive sign bit, matching
total_cmp including signed zero and NaN payloads. Booleans use 0/1.
Variable bytes escape zero as 00 FF and terminate with 00 00; strings
are UTF-8 byte order, not locale collation. Concatenation is unambiguous
under a fixed schema.

Managed scalar tags are null 0, bool 1, u64 2, i64 3, f64 4, string 5,
bytes 6. Null sorts first and compares equal to null; equality uses the
same total order as indexes. Field values must match the declared schema.
An index tuple is the concatenated tagged scalar encodings. A nonunique
index appends the escaped/terminated primary key. Prefix upper bounds
increment the last non-FF byte and truncate; all-FF prefixes are unbounded.
Primary record IDs remain arbitrary byte strings. See RFC 0009 for namespaces.
