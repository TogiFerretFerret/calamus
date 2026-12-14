//! Minimal schema-less Protobuf wire codec for wire types 0, 1, 2 and 5.
//! Groups are rejected; this is not a generated-message runtime.
//! Field order and unknown field values are retained, but noncanonical
//! varints are normalized on encoding.

use calamus_codec::Codec;

const MAX_FIELD: u32 = (1 << 29) - 1;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WireValue {
    Varint(u64),
    Fixed64(u64),
    Bytes(Vec<u8>),
    Fixed32(u32),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub number: u32,
    pub value: WireValue,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Message(pub Vec<Field>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireError {
    Truncated,
    Overflow,
    InvalidField,
    UnsupportedWireType,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WireCodec;

fn put_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 128 {
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn take<'a>(input: &mut &'a [u8], size: usize) -> Result<&'a [u8], WireError> {
    if size > input.len() {
        return Err(WireError::Truncated);
    }
    let (head, tail) = input.split_at(size);
    *input = tail;
    Ok(head)
}

fn varint(input: &mut &[u8]) -> Result<u64, WireError> {
    let mut value = 0;
    for shift in (0..=63).step_by(7) {
        let b = take(input, 1)?[0];
        if shift == 63 && b > 1 {
            return Err(WireError::Overflow);
        }
        value |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(WireError::Overflow)
}

fn check_field(number: u32) -> Result<(), WireError> {
    if number == 0 || number > MAX_FIELD {
        return Err(WireError::InvalidField);
    }
    Ok(())
}

impl Codec<Message> for WireCodec {
    type Error = WireError;

    fn encode(&self, value: &Message) -> Result<Vec<u8>, WireError> {
        let mut out = Vec::new();
        for field in &value.0 {
            check_field(field.number)?;
            let wire = match &field.value {
                WireValue::Varint(_) => 0,
                WireValue::Fixed64(_) => 1,
                WireValue::Bytes(_) => 2,
                WireValue::Fixed32(_) => 5,
            };
            put_varint((u64::from(field.number) << 3) | wire, &mut out);
            match &field.value {
                WireValue::Varint(v) => put_varint(*v, &mut out),
                WireValue::Fixed64(v) => out.extend_from_slice(&v.to_le_bytes()),
                WireValue::Bytes(v) => {
                    put_varint(u64::try_from(v.len()).map_err(|_| WireError::Overflow)?, &mut out);
                    out.extend_from_slice(v);
                }
                WireValue::Fixed32(v) => out.extend_from_slice(&v.to_le_bytes()),
            }
        }
        Ok(out)
    }

    fn decode(&self, mut input: &[u8]) -> Result<Message, WireError> {
        let mut fields = Vec::new();
        while !input.is_empty() {
            let tag = varint(&mut input)?;
            let number = u32::try_from(tag >> 3).map_err(|_| WireError::InvalidField)?;
            check_field(number)?;
            let value = match tag & 7 {
                0 => WireValue::Varint(varint(&mut input)?),
                1 => WireValue::Fixed64(u64::from_le_bytes(take(&mut input, 8)?.try_into().unwrap())),
                2 => {
                    let size = usize::try_from(varint(&mut input)?).map_err(|_| WireError::Overflow)?;
                    WireValue::Bytes(take(&mut input, size)?.to_vec())
                }
                5 => WireValue::Fixed32(u32::from_le_bytes(take(&mut input, 4)?.try_into().unwrap())),
                _ => return Err(WireError::UnsupportedWireType),
            };
            fields.push(Field { number, value });
        }
        Ok(Message(fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vector_and_roundtrip() {
        let message = Message(vec![
            Field { number: 1, value: WireValue::Varint(150) },
            Field { number: 2, value: WireValue::Bytes(b"hi".to_vec()) },
        ]);
        let bytes = vec![0x08, 0x96, 0x01, 0x12, 0x02, b'h', b'i'];
        assert_eq!(WireCodec.encode(&message), Ok(bytes.clone()));
        assert_eq!(WireCodec.decode(&bytes), Ok(message));
        let fixed = Message(vec![
            Field { number: 3, value: WireValue::Fixed32(u32::MAX) },
            Field { number: 4, value: WireValue::Fixed64(u64::MAX) },
        ]);
        assert_eq!(WireCodec.decode(&WireCodec.encode(&fixed).unwrap()), Ok(fixed));
    }

    #[test]
    fn rejects_malformed_input() {
        assert_eq!(WireCodec.decode(&[0]), Err(WireError::InvalidField));
        assert_eq!(WireCodec.decode(&[0x12, 4, 1]), Err(WireError::Truncated));
        assert_eq!(WireCodec.decode(&[0x0b]), Err(WireError::UnsupportedWireType));
        let mut overflow = vec![0x08];
        overflow.extend_from_slice(&[0xff; 10]);
        assert_eq!(WireCodec.decode(&overflow), Err(WireError::Overflow));
    }
}

/// Adapter for generated message types. Implement this trait on a generated
/// type or a local wrapper using its runtime's encode/decode operations.
pub trait GeneratedMessage: Sized {
    type Error;
    fn encode_message(&self)->Result<Vec<u8>,Self::Error>;
    fn decode_message(bytes:&[u8])->Result<Self,Self::Error>;
}
#[derive(Clone,Copy,Debug,Default)]
pub struct GeneratedCodec;
impl<T:GeneratedMessage> Codec<T> for GeneratedCodec{
    type Error=T::Error;
    fn encode(&self,value:&T)->Result<Vec<u8>,Self::Error>{value.encode_message()}
    fn decode(&self,bytes:&[u8])->Result<T,Self::Error>{T::decode_message(bytes)}
}

#[cfg(feature="reflection")]
pub mod reflection;
