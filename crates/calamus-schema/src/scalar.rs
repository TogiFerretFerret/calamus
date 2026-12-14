use crate::{FieldType, Record};
use std::{borrow::Cow, cmp::Ordering, marker::PhantomData};

#[derive(Clone, Debug)]
pub enum Scalar { Null, Bool(bool), U64(u64), I64(i64), F64(f64), String(String), Bytes(Vec<u8>) }
impl Scalar {
    fn tag(&self)->u8{match self{Self::Null=>0,Self::Bool(_)=>1,Self::U64(_)=>2,Self::I64(_)=>3,Self::F64(_)=>4,Self::String(_)=>5,Self::Bytes(_)=>6}}
    pub fn kind(&self) -> Option<FieldType> {
        Some(match self { Self::Null => return None, Self::Bool(_) => FieldType::Bool, Self::U64(_) => FieldType::U64,
            Self::I64(_) => FieldType::I64, Self::F64(_) => FieldType::F64, Self::String(_) => FieldType::String, Self::Bytes(_) => FieldType::Bytes })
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
