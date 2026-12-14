//! Managed namespaces use a reserved prefix. Raw key APIs must not write it.
use calamus_schema::{Schema,Field,FieldType,Index};
use calamus_txn::{Transaction,TxnError};
use calamus_key::push_str;
const ROOT:&[u8]=calamus_txn::MANAGED_PREFIX;
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct Descriptor { pub schema:Schema,pub version:u64,pub codec:String }
#[derive(Debug)]
pub enum CatalogFailure { Transaction(TxnError),Invalid,Duplicate,Missing,Mismatch,Corrupt }
impl From<TxnError> for CatalogFailure{fn from(e:TxnError)->Self{Self::Transaction(e)}}
fn namespace(kind:u8,name:&str)->Vec<u8>{let mut k=ROOT.to_vec();k.push(kind);push_str(&mut k,name);k}
impl Descriptor {
    pub fn record_prefix(&self)->Vec<u8>{namespace(1,&self.schema.name)}
    pub fn record_key(&self,id:&[u8])->Vec<u8>{let mut k=self.record_prefix();k.extend_from_slice(id);k}
    pub fn index_prefix(&self,name:&str)->Vec<u8>{let mut k=namespace(2,&self.schema.name);push_str(&mut k,name);k}
    pub fn catalog_key(&self)->Vec<u8>{namespace(0,&self.schema.name)}
    pub fn encode(&self)->Result<Vec<u8>,CatalogFailure>{
        self.schema.validate().map_err(|_|CatalogFailure::Invalid)?;
        if self.version==0||self.codec.is_empty(){return Err(CatalogFailure::Invalid)}
        let mut out=b"CAT1".to_vec();out.extend_from_slice(&self.version.to_le_bytes());
        put(&mut out,&self.schema.name)?;put(&mut out,&self.codec)?;count(&mut out,self.schema.fields.len())?;
        for f in &self.schema.fields{put(&mut out,&f.name)?;out.push(match f.kind{FieldType::Bool=>0,FieldType::U64=>1,FieldType::I64=>2,FieldType::F64=>3,FieldType::String=>4,FieldType::Bytes=>5,FieldType::U128=>6,FieldType::I128=>7,FieldType::Uuid=>8,FieldType::Timestamp=>9,FieldType::Enum=>10});out.push(u8::from(f.nullable));}
        count(&mut out,self.schema.indexes.len())?;
        for i in &self.schema.indexes{put(&mut out,&i.name)?;out.push(u8::from(i.unique));count(&mut out,i.fields.len())?;for f in &i.fields{put(&mut out,f)?;}}
        Ok(out)
    }
    pub fn decode(mut b:&[u8])->Result<Self,CatalogFailure>{
        if take(&mut b,4)?!=b"CAT1"{return Err(CatalogFailure::Corrupt)}
        let version=u64::from_le_bytes(take(&mut b,8)?.try_into().unwrap());
        let name=string(&mut b)?;let codec=string(&mut b)?;let mut fields=Vec::new();
        for _ in 0..number(&mut b)?{let name=string(&mut b)?;let kind=match take(&mut b,1)?[0]{0=>FieldType::Bool,1=>FieldType::U64,2=>FieldType::I64,3=>FieldType::F64,4=>FieldType::String,5=>FieldType::Bytes,6=>FieldType::U128,7=>FieldType::I128,8=>FieldType::Uuid,9=>FieldType::Timestamp,10=>FieldType::Enum,_=>return Err(CatalogFailure::Corrupt)};fields.push(Field{name,kind,nullable:boolean(&mut b)?});}
        let mut indexes=Vec::new();
        for _ in 0..number(&mut b)?{let name=string(&mut b)?;let unique=boolean(&mut b)?;let mut fields=Vec::new();for _ in 0..number(&mut b)?{fields.push(string(&mut b)?);}indexes.push(Index{name,fields,unique});}
        let d=Self{schema:Schema{name,fields,indexes},version,codec};
        if !b.is_empty(){return Err(CatalogFailure::Corrupt)}d.encode()?;Ok(d)
    }
}
fn count(out:&mut Vec<u8>,n:usize)->Result<(),CatalogFailure>{out.extend_from_slice(&u32::try_from(n).map_err(|_|CatalogFailure::Invalid)?.to_le_bytes());Ok(())}
fn put(out:&mut Vec<u8>,s:&str)->Result<(),CatalogFailure>{count(out,s.len())?;out.extend_from_slice(s.as_bytes());Ok(())}
fn take<'a>(b:&mut &'a[u8],n:usize)->Result<&'a[u8],CatalogFailure>{if n>b.len(){return Err(CatalogFailure::Corrupt)}let(a,r)=b.split_at(n);*b=r;Ok(a)}
fn number(b:&mut &[u8])->Result<usize,CatalogFailure>{let n=u32::from_le_bytes(take(b,4)?.try_into().unwrap()) as usize;if n>b.len(){return Err(CatalogFailure::Corrupt)}Ok(n)}
fn string(b:&mut &[u8])->Result<String,CatalogFailure>{let n=number(b)?;String::from_utf8(take(b,n)?.to_vec()).map_err(|_|CatalogFailure::Corrupt)}
fn boolean(b:&mut &[u8])->Result<bool,CatalogFailure>{match take(b,1)?[0]{0=>Ok(false),1=>Ok(true),_=>Err(CatalogFailure::Corrupt)}}
pub struct PersistentCatalog;
impl PersistentCatalog{
    pub fn get(tx:&Transaction,name:&str)->Result<Option<Descriptor>,CatalogFailure>{
        tx.get(&namespace(0,name))?.map(|b|{let d=Descriptor::decode(&b)?;if d.schema.name!=name{return Err(CatalogFailure::Corrupt)}Ok(d)}).transpose()
    }
    pub fn create(tx:&mut Transaction,d:&Descriptor)->Result<(),CatalogFailure>{
        if Self::get(tx,&d.schema.name)?.is_some(){return Err(CatalogFailure::Duplicate)}
        tx.apply_managed(std::collections::BTreeMap::from([(d.catalog_key(),Some(d.encode()?))]))?;Ok(())
    }
    pub fn require(tx:&Transaction,d:&Descriptor)->Result<(),CatalogFailure>{
        match Self::get(tx,&d.schema.name)?{Some(actual) if actual==*d=>Ok(()),Some(_)=>Err(CatalogFailure::Mismatch),None=>Err(CatalogFailure::Missing)}
    }
    pub fn list(tx:&Transaction)->Result<Vec<Descriptor>,CatalogFailure>{
        let mut prefix=ROOT.to_vec();prefix.push(0);
        tx.prefix(&prefix)?.into_iter().map(|(k,b)|{let d=Descriptor::decode(&b)?;if k!=d.catalog_key(){return Err(CatalogFailure::Corrupt)}Ok(d)}).collect()
    }
}
