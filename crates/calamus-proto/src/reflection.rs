//! Opt-in Prost reflection. DynamicMessage retains unknown wire fields;
//! generated types can be converted at the API boundary.
use calamus_schema::{Field,FieldType,Record,Scalar};
use calamus_codec::Codec;
use prost::Message;
use prost_reflect::{DynamicMessage,Kind,MessageDescriptor,ReflectMessage,Value};
use std::marker::PhantomData;
pub struct Reflected<T>{message:DynamicMessage,marker:PhantomData<fn()->T>}
impl<T:ReflectMessage+Default> Reflected<T>{
    pub fn from_generated(value:&T)->Self{Self{message:value.transcode_to_dynamic(),marker:PhantomData}}
    pub fn dynamic(&self)->&DynamicMessage{&self.message}
    pub fn dynamic_mut(&mut self)->&mut DynamicMessage{&mut self.message}
}
fn scalar_kind(kind:Kind)->Option<FieldType>{
    Some(match kind{
        Kind::Bool=>FieldType::Bool,
        Kind::Uint32|Kind::Uint64|Kind::Fixed32|Kind::Fixed64=>FieldType::U64,
        Kind::Int32|Kind::Int64|Kind::Sint32|Kind::Sint64|Kind::Sfixed32|Kind::Sfixed64=>FieldType::I64,
        Kind::Float|Kind::Double=>FieldType::F64,
        Kind::String=>FieldType::String,Kind::Bytes=>FieldType::Bytes,
        Kind::Enum(_)=>FieldType::Enum,Kind::Message(_)=>return None,
    })
}
fn fields(desc:MessageDescriptor,prefix:&str,nullable:bool,depth:usize,out:&mut Vec<Field>){
    if depth==0{return}
    for field in desc.fields(){
        if field.is_list()||field.is_map(){continue}
        let name=format!("{prefix}{}",field.name());
        let nullable=nullable||field.supports_presence();
        if let Kind::Message(child)=field.kind(){
            fields(child,&format!("{name}."),nullable,depth-1,out);
        }else if let Some(kind)=scalar_kind(field.kind()){out.push(Field{name,kind,nullable});}
    }
}
fn extract(message:&DynamicMessage,path:&str)->Option<Scalar>{
    let (name,rest)=path.split_once('.').map_or((path,None),|(a,b)|(a,Some(b)));
    let field=message.descriptor().get_field_by_name(name)?;
    if field.is_list()||field.is_map(){return None}
    if field.supports_presence()&&!message.has_field(&field){
        if let Some(rest)=rest{
            if let Kind::Message(desc)=field.kind(){return extract(&DynamicMessage::new(desc),rest).map(|_|Scalar::Null)}
            return None
        }
        return scalar_kind(field.kind()).map(|_|Scalar::Null)
    }
    let value=message.get_field(&field);
    if let Some(rest)=rest{return match value.as_ref(){Value::Message(child)=>extract(child,rest),_=>None}}
    Some(match value.as_ref(){
        Value::Bool(v)=>Scalar::Bool(*v),Value::U32(v)=>Scalar::U64(u64::from(*v)),Value::U64(v)=>Scalar::U64(*v),
        Value::I32(v)=>Scalar::I64(i64::from(*v)),Value::I64(v)=>Scalar::I64(*v),Value::F32(v)=>Scalar::F64(f64::from(*v)),Value::F64(v)=>Scalar::F64(*v),
        Value::String(v)=>Scalar::String(v.clone()),Value::Bytes(v)=>Scalar::Bytes(v.to_vec()),Value::EnumNumber(v)=>Scalar::Enum(*v),_=>return None,
    })
}
impl<T:ReflectMessage+Default> Record for Reflected<T>{
    const NAME:&'static str="Protobuf";
    fn fields()->Vec<Field>{let mut out=Vec::new();fields(T::default().descriptor(),"",false,8,&mut out);out}
    fn field(&self,name:&str)->Option<Scalar>{extract(&self.message,name)}
}
#[derive(Clone,Copy,Debug,Default)]
pub struct ReflectionCodec;
impl<T:ReflectMessage+Default> Codec<Reflected<T>> for ReflectionCodec{
    type Error=prost::DecodeError;
    fn encode(&self,value:&Reflected<T>)->Result<Vec<u8>,Self::Error>{Ok(value.message.encode_to_vec())}
    fn decode(&self,bytes:&[u8])->Result<Reflected<T>,Self::Error>{Ok(Reflected{message:DynamicMessage::decode(T::default().descriptor(),bytes)?,marker:PhantomData})}
}

/// Descriptor provider for generated messages from another crate. A local
/// marker type can implement this without an orphan-rule violation.
pub trait DescriptorProvider{
    const NAME:&'static str;
    fn descriptor()->MessageDescriptor;
}
pub struct DynamicRecord<P>{message:DynamicMessage,marker:PhantomData<fn()->P>}
impl<P:DescriptorProvider> DynamicRecord<P>{
    pub fn from_wire(bytes:&[u8])->Result<Self,prost::DecodeError>{Ok(Self{message:DynamicMessage::decode(P::descriptor(),bytes)?,marker:PhantomData})}
    pub fn from_message<M:Message>(message:&M)->Result<Self,prost::DecodeError>{Self::from_wire(&message.encode_to_vec())}
    pub fn dynamic(&self)->&DynamicMessage{&self.message}
}
impl<P:DescriptorProvider> Record for DynamicRecord<P>{
    const NAME:&'static str=P::NAME;
    fn fields()->Vec<Field>{let mut out=Vec::new();fields(P::descriptor(),"",false,8,&mut out);out}
    fn field(&self,name:&str)->Option<Scalar>{extract(&self.message,name)}
}
impl<P:DescriptorProvider> Codec<DynamicRecord<P>> for ReflectionCodec{
    type Error=prost::DecodeError;
    fn encode(&self,value:&DynamicRecord<P>)->Result<Vec<u8>,Self::Error>{Ok(value.message.encode_to_vec())}
    fn decode(&self,bytes:&[u8])->Result<DynamicRecord<P>,Self::Error>{DynamicRecord::from_wire(bytes)}
}

#[cfg(test)]
mod tests{
    use super::*;
    #[derive(Clone,PartialEq,prost::Message)]
    struct Item{#[prost(int64,tag="1")] due:i64}
    impl ReflectMessage for Item{
        fn descriptor(&self)->MessageDescriptor{
            let descriptor:&[u8]=&[10,47,10,10,105,116,101,109,46,112,114,111,116,111,18,4,116,101,115,116,34,19,10,4,73,116,101,109,18,11,10,3,100,117,101,24,1,32,1,40,3,98,6,112,114,111,116,111,51];
            prost_reflect::DescriptorPool::decode(descriptor).unwrap().get_message_by_name("test.Item").unwrap()
        }
    }
    #[test]
    fn extracts_generated_fields_and_retains_unknown_wire_values(){
        let generated=Reflected::from_generated(&Item{due:7});
        assert_eq!(generated.field("due"),Some(Scalar::I64(7)));
        assert_eq!(Reflected::<Item>::fields()[0].name,"due");
        let bytes=[8u8,7,0x98,0x06,42]; // unknown field 99
        let reflected:Reflected<Item>=ReflectionCodec.decode(&bytes).unwrap();
        assert_eq!(reflected.field("due"),Some(Scalar::I64(7)));
        let encoded=ReflectionCodec.encode(&reflected).unwrap();
        let wire=crate::WireCodec.decode(&encoded).unwrap();
        assert!(wire.0.iter().any(|f|f.number==99&&f.value==crate::WireValue::Varint(42)));
    }
}

