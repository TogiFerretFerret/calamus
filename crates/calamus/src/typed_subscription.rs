//! Typed reactive projection queries. Collection and catalog dependencies
//! are conservative; result changes include full ordered replacement rows.
use crate::{Database,Generation,ManagedCollection,ManagedError,ProjectedRow,TxnError,codec::Codec,schema::Record,plan::TypedQuery,txn::{CommitWatch,WatchKey,ChangeFeed}};
use std::sync::mpsc::TryRecvError;
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum TypedEvent{Snapshot{generation:Generation,rows:Vec<ProjectedRow>},Replacement{from:Generation,to:Generation,rows:Vec<ProjectedRow>},ResetRequired{generation:Generation,rows:Vec<ProjectedRow>}}
pub struct TypedSubscription<R:Record,C>{db:Database,collection:ManagedCollection<R,C>,query:TypedQuery<R>,watch:CommitWatch,generation:Generation,delivered:Generation,rows:Vec<ProjectedRow>,initial:bool}
impl<R:Record,C:Codec<R>> TypedSubscription<R,C>{
    pub fn subscribe(db:Database,collection:ManagedCollection<R,C>,query:TypedQuery<R>)->Result<Self,ManagedError<C::Error>>{
        let(_,watch)=db.watch(vec![WatchKey::Point(collection.descriptor().catalog_key()),WatchKey::Prefix(collection.descriptor().record_prefix())])?;
        // Register first; a commit between registration and this transaction
        // leaves a queued wakeup, and cannot be lost.
        let tx=db.begin()?;let generation=tx.generation();let rows=collection.project(&tx,&query)?;tx.abort();
        Ok(Self{db,collection,query,watch,generation,delivered:generation,rows,initial:true})
    }
    fn first(&mut self)->Option<TypedEvent>{if !self.initial{return None}self.initial=false;Some(TypedEvent::Snapshot{generation:self.generation,rows:self.rows.clone()})}
    fn refresh(&mut self)->Result<Option<TypedEvent>,ManagedError<C::Error>>{
        let tx=self.db.begin()?;let to=tx.generation();if to==self.generation{return Ok(None)}
        let feed=self.db.changes_since(self.generation)?;
        let reset=matches!(&feed,ChangeFeed::ResetRequired{..});
        // Skip query execution when every record mutation preserves the
        // filter, ordering and projected fields. Inserts/deletes and schema
        // changes conservatively invalidate. Only examine visible batches.
        if let ChangeFeed::Batches(batches)=feed{
            let spec=self.query.spec();
            let mut fields:std::collections::BTreeSet<String>=spec.projection.iter().cloned().collect();
            if fields.is_empty(){fields.extend(self.collection.descriptor().schema.fields.iter().map(|f|f.name.clone()));}
            fields.extend(spec.order.iter().map(|o|o.field.clone()));
            fn used(p:&crate::expr::Predicate,fields:&mut std::collections::BTreeSet<String>){
                use crate::expr::Predicate;
                match p{Predicate::Compare{field,..}=>{fields.insert(field.clone());},Predicate::And(a,b)|Predicate::Or(a,b)=>{used(a,fields);used(b,fields);},Predicate::Not(a)=>used(a,fields),Predicate::True=>{}}
            }
            used(&spec.predicate,&mut fields);
            let prefix=self.collection.descriptor().record_prefix();let catalog=self.collection.descriptor().catalog_key();
            let mut relevant=false;
            'changes:for batch in batches.into_iter().filter(|b|b.generation<=to){
                for change in batch.changes{
                    if change.key==catalog{relevant=true;break 'changes}
                    if !change.key.starts_with(&prefix){continue}
                    if let (Some(before),Some(after))=(change.before,change.after){
                        let a=self.collection.decode(&before)?;let b=self.collection.decode(&after)?;
                        if fields.iter().any(|f|a.field(f)!=b.field(f)){relevant=true;break 'changes}
                    }else{relevant=true;break 'changes}
                }
            }
            if !relevant{self.generation=to;return Ok(None)}
        }
        let rows=self.collection.project(&tx,&self.query)?;tx.abort();
        let from=self.delivered;self.generation=to;let changed=self.rows!=rows;self.rows=rows;
        if reset||changed{self.delivered=to;}
        Ok(if reset{Some(TypedEvent::ResetRequired{generation:to,rows:self.rows.clone()})}else if changed{Some(TypedEvent::Replacement{from,to,rows:self.rows.clone()})}else{None})
    }
    pub fn try_next(&mut self)->Result<Option<TypedEvent>,ManagedError<C::Error>>{
        if let Some(event)=self.first(){return Ok(Some(event))}
        match self.watch.try_wait(){Ok(())=>self.refresh(),Err(TryRecvError::Empty)=>Ok(None),Err(TryRecvError::Disconnected)=>Err(TxnError::Poisoned.into())}
    }
    pub fn recv(&mut self)->Result<TypedEvent,ManagedError<C::Error>>{
        if let Some(event)=self.first(){return Ok(event)}
        loop{self.watch.wait().map_err(|_|TxnError::Poisoned)?;if let Some(event)=self.refresh()?{return Ok(event)}}
    }
}
