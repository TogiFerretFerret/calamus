//! Versioned, transactional collection statistics. Samples are deterministic
//! evenly spaced by ordinal only after a bounded first-N sample (documented bias).
use crate::{ManagedCollection,ManagedError,Transaction,catalog::PersistentCatalog,codec::Codec,schema::{Record,Scalar},plan::RelationEstimate};
use std::collections::BTreeMap;
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct FieldStatistics{pub distinct_sample:u64,pub quantiles:Vec<Scalar>}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct CollectionStatistics{pub schema_version:u64,pub rows:u64,pub sampled:u64,pub fields:BTreeMap<String,FieldStatistics>}
impl CollectionStatistics{
    pub fn estimate(&self,fields:&[String])->RelationEstimate{
        RelationEstimate{rows:self.rows,distinct:fields.iter().map(|f|self.fields.get(f).map_or(self.rows.max(1),|s|s.distinct_sample.saturating_mul(self.rows).checked_div(self.sampled.max(1)).unwrap_or(1).clamp(1,self.rows.max(1)))).collect()}
    }
}
impl<R:Record,C:Codec<R>> ManagedCollection<R,C>{
    fn statistics_key(&self)->Vec<u8>{let mut k=crate::txn::MANAGED_PREFIX.to_vec();k.push(3);crate::key::push_str(&mut k,&self.descriptor.schema.name);k}
    /// Persist first-N sample histograms; statistics are advisory and may be stale.
    pub fn analyze(&self,tx:&mut Transaction,sample:usize,max_bytes:usize)->Result<CollectionStatistics,ManagedError<C::Error>>{
        if sample==0||sample>100000{return Err(ManagedError::Limit)}
        PersistentCatalog::require(tx,&self.descriptor)?;
        let prefix=self.descriptor.record_prefix();let mut rows=0u64;let mut sampled=0u64;let mut bytes=0usize;
        let mut values:BTreeMap<String,Vec<Scalar>>=self.descriptor.schema.fields.iter().map(|f|(f.name.clone(),Vec::new())).collect();
        tx.visit_range(Some(&prefix),crate::key::prefix_end(&prefix).as_deref(),|_,v|{
            rows+=1;if sampled<sample as u64{
                let record=self.decode(&v)?;
                for (name,values) in &mut values{let value=record.field(name).ok_or(ManagedError::Schema)?;bytes=bytes.saturating_add(value.memory_bytes());if bytes>max_bytes{return Err(ManagedError::Limit)}values.push(value);}
                sampled+=1;
            }Ok(true)
        })?;
        let fields=values.into_iter().map(|(name,mut v)|{v.sort();let distinct=if v.is_empty(){0}else{1+v.windows(2).filter(|w|w[0]!=w[1]).count() as u64};let quantiles=(0..v.len().min(16)).map(|i|v[i*(v.len()-1)/v.len().min(16).saturating_sub(1).max(1)].clone()).collect();(name,FieldStatistics{distinct_sample:distinct,quantiles})}).collect();
        let stats=CollectionStatistics{schema_version:self.descriptor.version,rows,sampled,fields};
        let mut out=b"ST01".to_vec();for n in [stats.schema_version,rows,sampled]{out.extend(n.to_le_bytes())}
        for field in &self.descriptor.schema.fields{let s=&stats.fields[&field.name];out.extend(s.distinct_sample.to_le_bytes());out.push(s.quantiles.len() as u8);for v in &s.quantiles{v.encode(&mut out)}}
        tx.apply_managed(BTreeMap::from([(self.statistics_key(),Some(out))]))?;Ok(stats)
    }
    pub fn statistics(&self,tx:&Transaction)->Result<Option<CollectionStatistics>,ManagedError<C::Error>>{
        PersistentCatalog::require(tx,&self.descriptor)?;
        let Some(raw)=tx.get(&self.statistics_key())? else{return Ok(None)};
        let Some(mut b)=raw.strip_prefix(b"ST01") else{return Err(ManagedError::Corrupt)};
        fn n64(b:&mut &[u8])->Option<u64>{let(a,r)=b.split_at_checked(8)?;*b=r;Some(u64::from_le_bytes(a.try_into().ok()?))}
        let version=n64(&mut b).ok_or(ManagedError::Corrupt)?;if version!=self.descriptor.version{return Ok(None)}
        let rows=n64(&mut b).ok_or(ManagedError::Corrupt)?;let sampled=n64(&mut b).ok_or(ManagedError::Corrupt)?;
        if sampled>rows{return Err(ManagedError::Corrupt)}
        let mut fields=BTreeMap::new();
        for f in &self.descriptor.schema.fields{let distinct_sample=n64(&mut b).ok_or(ManagedError::Corrupt)?;let(&count,rest)=b.split_first().ok_or(ManagedError::Corrupt)?;b=rest;if count>16||distinct_sample>sampled{return Err(ManagedError::Corrupt)}let mut quantiles=Vec::new();for _ in 0..count{quantiles.push(Scalar::decode_prefix(&mut b).ok_or(ManagedError::Corrupt)?);}fields.insert(f.name.clone(),FieldStatistics{distinct_sample,quantiles});}
        if !b.is_empty(){return Err(ManagedError::Corrupt)}Ok(Some(CollectionStatistics{schema_version:version,rows,sampled,fields}))
    }
}
