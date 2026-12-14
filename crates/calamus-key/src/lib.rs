//! Experimental, schema-directed, lexicographically ordered key primitives.
//!
//! No type tags: comparisons are valid only under the same field schema.
//! Concatenate encodings of known field types to form composite keys.

pub fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_be_bytes());
}

pub fn push_i64(out: &mut Vec<u8>, value: i64) {
    push_u64(out, (value as u64) ^ (1 << 63));
}

pub fn push_bool(out: &mut Vec<u8>, value: bool) {
    out.push(u8::from(value));
}

/// Matches Rust's f64::total_cmp, including signed zero and NaN bit patterns.
pub fn push_f64(out: &mut Vec<u8>, value: f64) {
    let bits = value.to_bits();
    let ordered = if bits >> 63 != 0 { !bits } else { bits ^ (1 << 63) };
    push_u64(out, ordered);
}

/// Zero bytes escape as 00 FF; 00 00 terminates a field.
/// Preserves byte order and separates variable-length composite fields.
pub fn push_bytes(out: &mut Vec<u8>, value: &[u8]) {
    for &byte in value {
        out.push(byte);
        if byte == 0 {
            out.push(0xff);
        }
    }
    out.extend_from_slice(&[0, 0]);
}

pub fn push_str(out: &mut Vec<u8>, value: &str) {
    push_bytes(out, value.as_bytes());
}

/// Exclusive upper bound of a raw encoded prefix. None means unbounded.
pub fn prefix_end(prefix: &[u8]) -> Option<Vec<u8>> {
    let index = prefix.iter().rposition(|&b| b != 0xff)?;
    let mut result = prefix[..=index].to_vec();
    result[index] += 1;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded<T>(value: T, push: impl FnOnce(&mut Vec<u8>, T)) -> Vec<u8> {
        let mut bytes = Vec::new();
        push(&mut bytes, value);
        bytes
    }

    #[test]
    fn integers_order() {
        let values = [i64::MIN, -100, -1, 0, 1, 256, i64::MAX];
        for pair in values.windows(2) {
            assert!(encoded(pair[0], push_i64) < encoded(pair[1], push_i64));
        }
    }

    #[test]
    fn float_total_order() {
        let mut values = [
            f64::NAN, -f64::NAN, f64::NEG_INFINITY, -1.0, -0.0, 0.0,
            1.0, f64::INFINITY, f64::from_bits(0x7ff0_0000_0000_0001),
        ];
        values.sort_by(f64::total_cmp);
        for pair in values.windows(2) {
            assert!(encoded(pair[0], push_f64) < encoded(pair[1], push_f64));
        }
    }

    #[test]
    fn bytes_order_and_tuple_boundaries() {
        let values: &[&[u8]] = &[b"", b"\0", b"\0\0", b"\0\xff", b"a", b"aa", b"\xff"];
        for pair in values.windows(2) {
            assert!(encoded(pair[0], push_bytes) < encoded(pair[1], push_bytes));
        }
        let mut a = Vec::new();
        push_str(&mut a, "ab");
        push_str(&mut a, "c");
        let mut b = Vec::new();
        push_str(&mut b, "a");
        push_str(&mut b, "bc");
        assert_ne!(a, b);
    }

    #[test]
    fn prefix_bounds() {
        assert_eq!(prefix_end(&[1, 255]), Some(vec![2]));
        assert_eq!(prefix_end(&[255]), None);
        assert_eq!(prefix_end(&[]), None);
    }
}
