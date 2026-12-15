use crate::{FieldType, Record};
use std::{borrow::Cow, cmp::Ordering, marker::PhantomData};

#[derive(Clone, Debug)]
pub enum Scalar { Null, Bool(bool), U64(u64), I64(i64), F64(f64), String(String), Bytes(Vec<u8>), U128(u128), I128(i128), Uuid([u8;16]), Timestamp(i64), Enum(i32) }
impl Scalar {
    fn tag(&self)->u8{match self{Self::Null=>0,Self::Bool(_)=>1,Self::U64(_)=>2,Self::I64(_)=>3,Self::F64(_)=>4,Self::String(_)=>5,Self::Bytes(_)=>6,Self::U128(_)=>7,Self::I128(_)=>8,Self::Uuid(_)=>9,Self::Timestamp(_)=>10,Self::Enum(_)=>11}}
    pub fn kind(&self) -> Option<FieldType> {
        Some(match self { Self::Null => return None, Self::Bool(_) => FieldType::Bool, Self::U64(_) => FieldType::U64,
            Self::I64(_) => FieldType::I64, Self::F64(_) => FieldType::F64, Self::String(_) => FieldType::String, Self::Bytes(_) => FieldType::Bytes, Self::U128(_)=>FieldType::U128,Self::I128(_)=>FieldType::I128,Self::Uuid(_)=>FieldType::Uuid,Self::Timestamp(_)=>FieldType::Timestamp,Self::Enum(_)=>FieldType::Enum })
    }
    pub fn encode(&self, out: &mut Vec<u8>) {
        use calamus_key::*;
        match self {
            Self::Null => out.push(0),
            Self::Bool(v) => { out.push(1); push_bool(out,*v); }
            Self::U64(v) => { out.push(2); push_u64(out,*v); }
            Self::I64(v) => { out.push(3); push_i64(out,*v); }
            Self::F64(v) => { out.push(4); push_f64(out,*v); }
            Self::String(v) => { out.push(5); push_str(out,v); }
            Self::Bytes(v) => { out.push(6); push_bytes(out,v); }
            Self::U128(v)=>{out.push(7);out.extend(v.to_be_bytes());}
            Self::I128(v)=>{out.push(8);out.extend(((*v as u128)^(1<<127)).to_be_bytes());}
            Self::Uuid(v)=>{out.push(9);out.extend(v);}
            Self::Timestamp(v)=>{out.push(10);push_i64(out,*v);}
            Self::Enum(v)=>{out.push(11);push_i64(out,i64::from(*v));}
        }
    }
}
impl PartialEq for Scalar { fn eq(&self, other: &Self) -> bool { self.cmp(other)==Ordering::Equal } }
impl Eq for Scalar {}
impl PartialOrd for Scalar { fn partial_cmp(&self, other:&Self)->Option<Ordering>{ Some(self.cmp(other)) } }
impl Ord for Scalar {
    fn cmp(&self, other:&Self)->Ordering {
        match (self,other) {
            (Self::Null,Self::Null)=>Ordering::Equal,
            (Self::Bool(a),Self::Bool(b))=>a.cmp(b),
            (Self::U64(a),Self::U64(b))=>a.cmp(b),
            (Self::I64(a),Self::I64(b))=>a.cmp(b),
            (Self::F64(a),Self::F64(b))=>a.total_cmp(b),
            (Self::String(a),Self::String(b))=>a.cmp(b),
            (Self::Bytes(a),Self::Bytes(b))=>a.cmp(b),
            (Self::U128(a),Self::U128(b))=>a.cmp(b),
            (Self::I128(a),Self::I128(b))=>a.cmp(b),
            (Self::Uuid(a),Self::Uuid(b))=>a.cmp(b),
            (Self::Timestamp(a),Self::Timestamp(b))=>a.cmp(b),
            (Self::Enum(a),Self::Enum(b))=>a.cmp(b),
            _=>self.tag().cmp(&other.tag()),
        }
    }
}
pub trait FieldValue {
    const KIND: FieldType;
    const NULLABLE: bool = false;
    fn scalar(&self)->Scalar;
}
macro_rules! scalar {
    ($ty:ty,$kind:ident,$convert:expr) => {
        impl FieldValue for $ty {
            const KIND:FieldType=FieldType::$kind;
            fn scalar(&self)->Scalar { ($convert)(self) }
        }
    };
}
scalar!(bool,Bool,|v:&bool|Scalar::Bool(*v));
scalar!(u64,U64,|v:&u64|Scalar::U64(*v));
scalar!(u32,U64,|v:&u32|Scalar::U64(u64::from(*v)));
scalar!(u16,U64,|v:&u16|Scalar::U64(u64::from(*v)));
scalar!(u8,U64,|v:&u8|Scalar::U64(u64::from(*v)));
scalar!(i64,I64,|v:&i64|Scalar::I64(*v));
scalar!(i32,I64,|v:&i32|Scalar::I64(i64::from(*v)));
scalar!(i16,I64,|v:&i16|Scalar::I64(i64::from(*v)));
scalar!(i8,I64,|v:&i8|Scalar::I64(i64::from(*v)));
scalar!(u128,U128,|v:&u128|Scalar::U128(*v));
scalar!(i128,I128,|v:&i128|Scalar::I128(*v));
scalar!(f32,F64,|v:&f32|Scalar::F64(f64::from(*v)));
#[derive(Clone,Copy,Debug,Eq,PartialEq)] pub struct Uuid(pub [u8;16]);
/// Signed Unix microseconds.
#[derive(Clone,Copy,Debug,Eq,PartialEq)] pub struct Timestamp(pub i64);
#[derive(Clone,Copy,Debug,Eq,PartialEq)] pub struct EnumNumber(pub i32);
scalar!(Uuid,Uuid,|v:&Uuid|Scalar::Uuid(v.0));
scalar!(Timestamp,Timestamp,|v:&Timestamp|Scalar::Timestamp(v.0));
scalar!(EnumNumber,Enum,|v:&EnumNumber|Scalar::Enum(v.0));
scalar!(f64,F64,|v:&f64|Scalar::F64(*v));
scalar!(String,String,|v:&String|Scalar::String(v.clone()));
scalar!(Vec<u8>,Bytes,|v:&Vec<u8>|Scalar::Bytes(v.clone()));
impl<T:FieldValue> FieldValue for Option<T> {
    const KIND:FieldType=T::KIND;
    const NULLABLE:bool=true;
    fn scalar(&self)->Scalar { self.as_ref().map_or(Scalar::Null,FieldValue::scalar) }
}
pub struct FieldRef<R:Record,T:FieldValue> { name:Cow<'static,str>, marker:PhantomData<fn()->(R,T)> }
impl<R:Record,T:FieldValue> Clone for FieldRef<R,T>{fn clone(&self)->Self{Self{name:self.name.clone(),marker:PhantomData}}}
impl<R:Record,T:FieldValue> FieldRef<R,T> {
    pub const fn new(name:&'static str)->Self{Self{name:Cow::Borrowed(name),marker:PhantomData}}
    pub fn path(name:String)->Self{Self{name:Cow::Owned(name),marker:PhantomData}}
    pub fn name(&self)->&str{&self.name}
}

pub trait OptionalRecord {
    type Inner:Record;
    fn optional_field(&self,name:&str)->Option<Scalar>;
}
impl<T:Record> OptionalRecord for Option<T>{
    type Inner=T;
    fn optional_field(&self,name:&str)->Option<Scalar>{
        match self{Some(record)=>record.field(name),None=>T::fields().iter().any(|f|f.name==name).then_some(Scalar::Null)}
    }
}
impl Scalar{
    /// Account scalar payload plus its in-memory representation, not allocator overhead.
    pub fn memory_bytes(&self)->usize{
        std::mem::size_of::<Self>().saturating_add(match self{Self::String(v)=>v.len(),Self::Bytes(v)=>v.len(),_=>0})
    }
}

impl Scalar{
    /// Decode one self-delimiting ordered scalar, leaving subsequent tuple fields.
    pub fn decode_prefix(input:&mut &[u8])->Option<Self>{
        fn take<'a>(input:&mut &'a[u8],n:usize)->Option<&'a[u8]>{if n>input.len(){return None}let(a,b)=input.split_at(n);*input=b;Some(a)}
        fn n64(input:&mut &[u8])->Option<u64>{Some(u64::from_be_bytes(take(input,8)?.try_into().ok()?))}
        let tag=take(input,1)?[0];
        Some(match tag{
            0=>Self::Null,
            1=>Self::Bool(match take(input,1)?[0]{0=>false,1=>true,_=>return None}),
            2=>Self::U64(n64(input)?),3=>Self::I64((n64(input)?^(1<<63)) as i64),
            4=>{let n=n64(input)?;Self::F64(f64::from_bits(if n>>63==1{n^(1<<63)}else{!n}))},
            5|6=>{let mut bytes=Vec::new();loop{let b=take(input,1)?[0];if b!=0{bytes.push(b);continue}match take(input,1)?[0]{0=>break,255=>bytes.push(0),_=>return None}}if tag==5{Self::String(String::from_utf8(bytes).ok()?)}else{Self::Bytes(bytes)}},
            7=>Self::U128(u128::from_be_bytes(take(input,16)?.try_into().ok()?)),
            8=>Self::I128((u128::from_be_bytes(take(input,16)?.try_into().ok()?)^(1<<127)) as i128),
            9=>Self::Uuid(take(input,16)?.try_into().ok()?),
            10=>Self::Timestamp((n64(input)?^(1<<63)) as i64),
            11=>Self::Enum(i32::try_from((n64(input)?^(1<<63)) as i64).ok()?),
            _=>return None,
        })
    }
}
#[cfg(test)]
mod decoding{
    use super::*;
    #[test]fn scalar_tuple_roundtrip(){
        let values=[Scalar::Null,Scalar::Bool(true),Scalar::U64(u64::MAX),Scalar::I64(i64::MIN),Scalar::F64(-0.0),Scalar::F64(f64::NAN),Scalar::String("x\0y".into()),Scalar::Bytes(vec![0,255]),Scalar::U128(u128::MAX),Scalar::I128(i128::MIN),Scalar::Uuid([4;16]),Scalar::Timestamp(-1),Scalar::Enum(-5)];
        let mut encoded=Vec::new();for v in &values{v.encode(&mut encoded)}
        let mut input=encoded.as_slice();for v in values{assert_eq!(Scalar::decode_prefix(&mut input),Some(v));}assert!(input.is_empty());
    }
}
