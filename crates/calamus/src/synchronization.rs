//! Application-independent transactional checkpoint and outbox primitives.
//! No provider networking, authorization, or server conflict policy.
use crate::{Database,Generation,Transaction,TxnError,key};
#[derive(Debug)]
pub enum SyncError<E>{Transaction(TxnError),Application(E),CheckpointMismatch,OutboxConflict}
impl<E> From<TxnError> for SyncError<E>{fn from(e:TxnError)->Self{Self::Transaction(e)}}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum ImportResult{Applied(Generation),AlreadyApplied}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct OutboxEntry{pub id:Vec<u8>,pub payload:Vec<u8>}
#[derive(Clone,Debug)]
pub struct SyncStore{prefix:Vec<u8>}
impl SyncStore{
    /// Independent scope for provider, instance and stream. The application
    /// must reserve this raw namespace from unrelated raw-key consumers.
    pub fn new(provider:&str,instance:&str,stream:&str)->Self{
        let mut prefix=b"\xfeCLSYNC1".to_vec();for s in [provider,instance,stream]{key::push_str(&mut prefix,s);}Self{prefix}
    }
    fn checkpoint_key(&self)->Vec<u8>{let mut k=self.prefix.clone();k.push(0);k}
    fn outbox_prefix(&self)->Vec<u8>{let mut k=self.prefix.clone();k.push(1);k}
    fn outbox_key(&self,id:&[u8])->Vec<u8>{let mut k=self.outbox_prefix();k.extend(id);k}
    pub fn checkpoint(&self,tx:&Transaction)->Result<Option<Vec<u8>>,TxnError>{tx.get(&self.checkpoint_key())}
    /// Apply a provider page and its opaque next checkpoint atomically.
    /// The provider must not reuse a checkpoint for a different page.
    pub fn import<E>(&self,db:&Database,expected:Option<&[u8]>,next:&[u8],apply:impl FnOnce(&mut Transaction)->Result<(),E>)->Result<ImportResult,SyncError<E>>{
        let mut tx=db.begin()?;let current=self.checkpoint(&tx)?;
        if current.as_deref()==Some(next){return Ok(ImportResult::AlreadyApplied)}
        if current.as_deref()!=expected{return Err(SyncError::CheckpointMismatch)}
        apply(&mut tx).map_err(SyncError::Application)?;
        tx.put(self.checkpoint_key(),next.to_vec())?;
        Ok(ImportResult::Applied(tx.commit()?))
    }
    /// Persist a local edit and its idempotency-keyed outbox message together.
    pub fn local_edit<E>(&self,db:&Database,id:&[u8],payload:&[u8],apply:impl FnOnce(&mut Transaction)->Result<(),E>)->Result<Generation,SyncError<E>>{
        let mut tx=db.begin()?;let k=self.outbox_key(id);
        if let Some(existing)=tx.get(&k)?{
            if existing!=payload{return Err(SyncError::OutboxConflict)}
            return Ok(tx.generation())
        }
        apply(&mut tx).map_err(SyncError::Application)?;
        tx.put(k,payload.to_vec())?;Ok(tx.commit()?)
    }
    pub fn pending(&self,tx:&Transaction,max_rows:usize,max_bytes:usize)->Result<Vec<OutboxEntry>,TxnError>{
        let prefix=self.outbox_prefix();
        tx.range_budgeted(Some(&prefix),key::prefix_end(&prefix).as_deref(),max_rows,max_bytes).map(|rows|rows.into_iter().map(|(k,payload)|OutboxEntry{id:k[prefix.len()..].to_vec(),payload}).collect())
    }
    /// Acknowledge exactly the expected pending payload. Repeated acks are
    /// harmless. IDs must never be reused after acknowledgement.
    pub fn acknowledge(&self,db:&Database,id:&[u8],payload:&[u8])->Result<bool,SyncError<std::convert::Infallible>>{
        let mut tx=db.begin()?;let k=self.outbox_key(id);
        let Some(existing)=tx.get(&k)? else{return Ok(false)};
        if existing!=payload{return Err(SyncError::OutboxConflict)}
        tx.delete(&k)?;tx.commit()?;Ok(true)
    }
}
