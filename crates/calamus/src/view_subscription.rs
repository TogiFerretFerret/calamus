//! Feed-backed incremental typed relational views. Sources project typed
//! records into scalars; each published feed batch updates only affected
//! buckets. Retention gaps rebuild against one coherent snapshot.
use crate::{Database,Generation,ManagedCollection,ProjectedRow,TypedEvent,codec::Codec,schema::Record,plan::TypedQuery,txn::{CommitWatch,WatchKey,ChangeFeed},reactive::{IncrementalView,ViewSpec,InputChange,ViewStats},exec::RelError};
use std::sync::mpsc::TryRecvError;
#[derive(Debug)]
pub enum ViewError{Transaction(crate::TxnError),Relational(RelError),Source(String),Schema,Closed}
impl From<crate::TxnError> for ViewError{fn from(e:crate::TxnError)->Self{Self::Transaction(e)}}
impl From<RelError> for ViewError{fn from(e:RelError)->Self{Self::Relational(e)}}
type Project=Box<dyn Fn(&[u8])->Result<Option<ProjectedRow>,ViewError>>;
pub struct ViewSource{prefix:Vec<u8>,catalog:Vec<u8>,descriptor:Vec<u8>,project:Project}
impl ViewSource{
    pub fn managed<R:Record+'static,C:Codec<R>+'static>(collection:ManagedCollection<R,C>,query:TypedQuery<R>)->Result<Self,ViewError> where C::Error:std::fmt::Debug{
        let plan=collection.explain(&query).map_err(|e|ViewError::Source(format!("{e:?}")))?;
        if plan.spec.limit.is_some()||plan.spec.distinct||!plan.spec.order.is_empty(){return Err(ViewError::Schema)}
        let prefix=collection.descriptor().record_prefix();let catalog=collection.descriptor().catalog_key();let descriptor=collection.descriptor().encode().map_err(|_|ViewError::Schema)?;
        let fields:Vec<_>=if plan.spec.projection.is_empty(){collection.descriptor().schema.fields.iter().map(|f|f.name.clone()).collect()}else{plan.spec.projection};
        let predicate=plan.spec.predicate;
        Ok(Self{prefix,catalog,descriptor,project:Box::new(move|bytes|{
            let record=collection.decode(bytes).map_err(|e|ViewError::Source(format!("{e:?}")))?;
            if !predicate.matches(&record){return Ok(None)}
            fields.iter().map(|f|record.field(f).ok_or(ViewError::Schema)).collect::<Result<ProjectedRow,_>>().map(Some)
        })})
    }
}
pub struct ViewSubscription{db:Database,sources:Vec<ViewSource>,watch:CommitWatch,spec:ViewSpec,view:IncrementalView,max_rows:usize,max_bytes:usize,generation:Generation,delivered:Generation,initial:bool}
impl ViewSubscription{
    pub fn subscribe(db:Database,sources:Vec<ViewSource>,spec:ViewSpec,max_rows:usize,max_bytes:usize)->Result<Self,ViewError>{
        if sources.len()!=if matches!(spec,ViewSpec::Join{..}){2}else{1}{return Err(ViewError::Schema)}
        let deps=sources.iter().flat_map(|s|[WatchKey::Prefix(s.prefix.clone()),WatchKey::Point(s.catalog.clone())]).collect();
        let(snapshot,watch)=db.watch(deps)?;
        let view=Self::build(&snapshot,&sources,spec.clone(),max_rows,max_bytes)?;
        let generation=snapshot.generation();
        Ok(Self{db,sources,watch,spec,view,max_rows,max_bytes,generation,delivered:generation,initial:true})
    }
    fn build(snapshot:&crate::txn::Snapshot,sources:&[ViewSource],spec:ViewSpec,max_rows:usize,max_bytes:usize)->Result<IncrementalView,ViewError>{
        let mut view=IncrementalView::new(spec,max_rows,max_bytes)?;
        let mut changes=Vec::new();let mut bytes=0usize;
        for (source,s) in sources.iter().enumerate(){
            if snapshot.tree().get(&s.catalog).map_err(crate::TxnError::from)?.as_ref()!=Some(&s.descriptor){return Err(ViewError::Schema)}
            for row in snapshot.tree().prefix(&s.prefix){
                let(k,v)=row.map_err(crate::TxnError::from)?;
                if let Some(after)=(s.project)(&v)?{
                    bytes=bytes.saturating_add(k.len()).saturating_add(crate::row_bytes(&after));
                    if changes.len()>=max_rows||bytes>max_bytes{return Err(RelError::Budget.into())}
                    changes.push(InputChange{source,id:k[s.prefix.len()..].to_vec(),after:Some(after)});
                }
            }
        }
        view.apply(changes)?;Ok(view)
    }
    pub fn stats(&self)->ViewStats{self.view.stats()}
    fn first(&mut self)->Option<TypedEvent>{if !self.initial{return None}self.initial=false;Some(TypedEvent::Snapshot{generation:self.generation,rows:self.view.rows()})}
    fn refresh(&mut self)->Result<Option<TypedEvent>,ViewError>{
        let snapshot=self.db.snapshot()?;let to=snapshot.generation();if to==self.generation{return Ok(None)}
        let before=self.view.rows();
        let reset=match self.db.changes_since(self.generation)?{
            ChangeFeed::ResetRequired{..}=>{self.view=Self::build(&snapshot,&self.sources,self.spec.clone(),self.max_rows,self.max_bytes)?;true}
            ChangeFeed::Batches(batches)=>{
                let mut changes=Vec::new();
                for batch in batches.into_iter().filter(|b|b.generation<=to){
                    for change in batch.changes{
                        for (source,s) in self.sources.iter().enumerate(){
                            if change.key==s.catalog{return Err(ViewError::Schema)}
                            if change.key.starts_with(&s.prefix){
                                let after=change.after.as_deref().map(|v|(s.project)(v)).transpose()?.flatten();
                                changes.push(InputChange{source,id:change.key[s.prefix.len()..].to_vec(),after});
                            }
                        }
                    }
                }
                self.view.apply(changes)?;false
            }
        };
        self.generation=to;let rows=self.view.rows();
        if reset||rows!=before{let from=self.delivered;self.delivered=to;Ok(Some(if reset{TypedEvent::ResetRequired{generation:to,rows}}else{TypedEvent::Replacement{from,to,rows}}))}else{Ok(None)}
    }
    pub fn try_next(&mut self)->Result<Option<TypedEvent>,ViewError>{
        if let Some(e)=self.first(){return Ok(Some(e))}
        match self.watch.try_wait(){Ok(())=>self.refresh(),Err(TryRecvError::Empty)=>Ok(None),Err(TryRecvError::Disconnected)=>Err(ViewError::Closed)}
    }
    pub fn recv(&mut self)->Result<TypedEvent,ViewError>{
        if let Some(e)=self.first(){return Ok(e)}
        loop{self.watch.wait().map_err(|_|ViewError::Closed)?;if let Some(e)=self.refresh()?{return Ok(e)}}
    }
}
