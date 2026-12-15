//! Durable typed collection handles. Index and record changes are one overlay.
use crate::{Transaction,TxnError,catalog::{Descriptor,PersistentCatalog,CatalogFailure},codec::Codec,schema::{Record,Schema,Index,Scalar},key};
use std::{collections::BTreeMap,marker::PhantomData};
#[derive(Debug)]
pub enum ManagedError<E>{Codec(E),Catalog(CatalogFailure),Transaction(TxnError),Schema,Unique(String),Corrupt,Limit}
impl<E> From<TxnError> for ManagedError<E>{fn from(e:TxnError)->Self{Self::Transaction(e)}}
impl<E> From<CatalogFailure> for ManagedError<E>{fn from(e:CatalogFailure)->Self{Self::Catalog(e)}}
#[derive(Debug)]
pub enum MigrationError<A,B>{Old(ManagedError<A>),New(ManagedError<B>)}
pub type RecordRows<R> = Vec<(Vec<u8>, R)>;
pub struct ManagedCollection<R,C>{pub(crate) descriptor:Descriptor,pub(crate) codec:C,marker:PhantomData<fn()->R>}
impl<R:Record,C:Codec<R>> ManagedCollection<R,C>{
    pub fn create(tx:&mut Transaction,name:&str,codec_id:&str,codec:C,indexes:Vec<Index>)->Result<Self,ManagedError<C::Error>>{
        let descriptor=Descriptor{schema:Schema{name:name.into(),fields:R::fields(),indexes},version:1,codec:codec_id.into()};
        PersistentCatalog::create(tx,&descriptor)?;
        Ok(Self{descriptor,codec,marker:PhantomData})
    }
    pub fn open(tx:&Transaction,name:&str,codec_id:&str,codec:C)->Result<Self,ManagedError<C::Error>>{
        let descriptor=PersistentCatalog::get(tx,name)?.ok_or(CatalogFailure::Missing)?;
        if descriptor.codec!=codec_id||descriptor.schema.fields!=R::fields(){return Err(ManagedError::Schema)}
        Ok(Self{descriptor,codec,marker:PhantomData})
    }
    pub fn descriptor(&self)->&Descriptor{&self.descriptor}
    pub fn decode(&self,bytes:&[u8])->Result<R,ManagedError<C::Error>>{self.codec.decode(bytes).map_err(ManagedError::Codec)}
    pub fn get(&self,tx:&Transaction,id:&[u8])->Result<Option<R>,ManagedError<C::Error>>{
        PersistentCatalog::require(tx,&self.descriptor)?;
        tx.get(&self.descriptor.record_key(id))?.map(|b|self.decode(&b)).transpose()
    }
    pub fn tuple(&self,record:&R,index:&Index)->Result<Vec<u8>,ManagedError<C::Error>>{
        let mut out=Vec::new();
        for name in &index.fields{let v=record.field(name).ok_or(ManagedError::Schema)?;v.encode(&mut out);}
        Ok(out)
    }
    fn index_key(&self,r:&R,index:&Index,id:&[u8])->Result<Vec<u8>,ManagedError<C::Error>>{
        let mut k=self.descriptor.index_prefix(&index.name);k.extend(self.tuple(r,index)?);
        if !index.unique{key::push_bytes(&mut k,id);}
        Ok(k)
    }
    fn validate(&self,record:&R)->Result<(),ManagedError<C::Error>>{
        for f in &self.descriptor.schema.fields{
            let value=record.field(&f.name).ok_or(ManagedError::Schema)?;
            if match value.kind(){None=>!f.nullable,Some(k)=>k!=f.kind}{return Err(ManagedError::Schema)}
        }
        Ok(())
    }
    pub fn put(&self,tx:&mut Transaction,id:&[u8],record:&R)->Result<(),ManagedError<C::Error>>{
        self.validate(record)?;
        let old=self.get(tx,id)?;
        let bytes=self.codec.encode(record).map_err(ManagedError::Codec)?;
        let mut writes=BTreeMap::new();
        for index in &self.descriptor.schema.indexes{
            if let Some(old)=&old{writes.insert(self.index_key(old,index,id)?,None);}
            let k=self.index_key(record,index,id)?;
            if index.unique && tx.get(&k)?.is_some_and(|v|v!=id){return Err(ManagedError::Unique(index.name.clone()))}
            writes.insert(k,Some(id.to_vec()));
        }
        writes.insert(self.descriptor.record_key(id),Some(bytes));tx.apply_managed(writes)?;Ok(())
    }
    pub fn delete(&self,tx:&mut Transaction,id:&[u8])->Result<bool,ManagedError<C::Error>>{
        let Some(old)=self.get(tx,id)? else{return Ok(false)};
        let mut writes=BTreeMap::new();
        for index in &self.descriptor.schema.indexes{writes.insert(self.index_key(&old,index,id)?,None);}
        writes.insert(self.descriptor.record_key(id),None);tx.apply_managed(writes)?;Ok(true)
    }
    pub fn scan(&self,tx:&Transaction)->Result<RecordRows<R>,ManagedError<C::Error>>{
        PersistentCatalog::require(tx,&self.descriptor)?;
        let prefix=self.descriptor.record_prefix();
        tx.prefix(&prefix)?.into_iter().map(|(k,v)|Ok((k[prefix.len()..].to_vec(),self.decode(&v)?))).collect()
    }
    /// Transactional index rebuild; record schema and codec stay unchanged.
    /// Stale handles fail the descriptor check after commit.
    pub fn rebuild_indexes(mut self,tx:&mut Transaction,indexes:Vec<Index>)->Result<Self,ManagedError<C::Error>>{
        let rows=self.scan(tx)?;
        let mut writes=BTreeMap::new();
        for index in &self.descriptor.schema.indexes{
            for (k,_) in tx.prefix(&self.descriptor.index_prefix(&index.name))?{writes.insert(k,None);}
        }
        self.descriptor.version=self.descriptor.version.checked_add(1).ok_or(ManagedError::Schema)?;
        self.descriptor.schema.indexes=indexes;
        let bytes=self.descriptor.encode()?;
        for (id,record) in &rows{
            for index in &self.descriptor.schema.indexes{
                let k=self.index_key(record,index,id)?;
                if index.unique && writes.get(&k).is_some_and(Option::is_some){return Err(ManagedError::Unique(index.name.clone()))}
                writes.insert(k,Some(id.clone()));
            }
        }
        writes.insert(self.descriptor.catalog_key(),Some(bytes));tx.apply_managed(writes)?;Ok(self)
    }
    /// Atomically transform records and rebuild all indexes with a new
    /// descriptor/codec. The caller supplies an explicit transformation.
    pub fn migrate<N:Record,D:Codec<N>>(self,tx:&mut Transaction,codec_id:&str,codec:D,indexes:Vec<Index>,
        mut transform:impl FnMut(R)->Result<N,D::Error>) -> Result<ManagedCollection<N,D>,MigrationError<C::Error,D::Error>> {
        let rows=self.scan(tx).map_err(MigrationError::Old)?;
        let mut writes=BTreeMap::new();
        for index in &self.descriptor.schema.indexes{
            for (k,_) in tx.prefix(&self.descriptor.index_prefix(&index.name)).map_err(ManagedError::from).map_err(MigrationError::Old)?{writes.insert(k,None);}
        }
        let version=self.descriptor.version.checked_add(1).ok_or(MigrationError::Old(ManagedError::Schema))?;
        let next=ManagedCollection{descriptor:Descriptor{schema:Schema{name:self.descriptor.schema.name.clone(),fields:N::fields(),indexes},version,codec:codec_id.into()},codec,marker:PhantomData};
        let descriptor=next.descriptor.encode().map_err(ManagedError::from).map_err(MigrationError::New)?;
        for (id,old) in rows{
            let record=transform(old).map_err(ManagedError::Codec).map_err(MigrationError::New)?;
            next.validate(&record).map_err(MigrationError::New)?;
            let bytes=next.codec.encode(&record).map_err(ManagedError::Codec).map_err(MigrationError::New)?;
            for index in &next.descriptor.schema.indexes{
                let k=next.index_key(&record,index,&id).map_err(MigrationError::New)?;
                if index.unique&&writes.get(&k).is_some_and(Option::is_some){return Err(MigrationError::New(ManagedError::Unique(index.name.clone())))}
                writes.insert(k,Some(id.clone()));
            }
            writes.insert(next.descriptor.record_key(&id),Some(bytes));
        }
        writes.insert(next.descriptor.catalog_key(),Some(descriptor));
        tx.apply_managed(writes).map_err(ManagedError::from).map_err(MigrationError::New)?;
        Ok(next)
    }
    pub fn index_tuple_prefix(&self,index:&Index,values:&[Scalar])->Vec<u8>{
        let mut k=self.descriptor.index_prefix(&index.name);for v in values{v.encode(&mut k);}k
    }
}

impl<R:Record,C:Codec<R>> ManagedCollection<R,C>{
    /// Audit all index entries against decoded primary rows. No mutation is
    /// performed; rebuild_indexes is the explicit repair operation.
    pub fn verify_indexes(&self,tx:&Transaction,max_rows:usize,max_bytes:usize)->Result<usize,ManagedError<C::Error>>{
        PersistentCatalog::require(tx,&self.descriptor)?;
        let prefix=self.descriptor.record_prefix();
        let rows=tx.range_budgeted(Some(&prefix),key::prefix_end(&prefix).as_deref(),max_rows,max_bytes)?;
        let mut count=0usize;
        for index in &self.descriptor.schema.indexes{
            let mut expected=BTreeMap::new();let mut bytes=0usize;
            for (k,v) in &rows{
                let id=&k[prefix.len()..];let record=self.decode(v)?;self.validate(&record)?;
                let index_key=self.index_key(&record,index,id)?;
                bytes=bytes.saturating_add(index_key.len()).saturating_add(id.len());
                if bytes>max_bytes{return Err(ManagedError::Limit)}
                if expected.insert(index_key,id.to_vec()).is_some(){return Err(ManagedError::Corrupt)}
            }
            let prefix=self.descriptor.index_prefix(&index.name);
            let actual:BTreeMap<_,_>=tx.range_budgeted(Some(&prefix),key::prefix_end(&prefix).as_deref(),max_rows,max_bytes)?.into_iter().collect();
            if actual!=expected{return Err(ManagedError::Corrupt)}
            count=count.checked_add(actual.len()).ok_or(ManagedError::Limit)?;
        }
        Ok(count)
    }
}
