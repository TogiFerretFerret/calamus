//! Push invalidations plus lazy delivery of coherent query results.
//! No background threads or blocking producer sends.
use crate::{Delta,diff};
use calamus_exec::{Row,execute};
use calamus_plan::{Access,Plan};
use calamus_txn::{Database,TxnError,CommitWatch,WatchKey,ChangeFeed};
use calamus_types::Generation;
use std::sync::mpsc::TryRecvError;
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum QueryEvent{Snapshot{generation:Generation,rows:Vec<Row>},Delta(Delta),ResetRequired{generation:Generation,rows:Vec<Row>}}
#[derive(Debug)]
pub enum SubscriptionError{Transaction(TxnError),Closed}
impl From<TxnError> for SubscriptionError{fn from(e:TxnError)->Self{Self::Transaction(e)}}
pub struct Subscription{db:Database,plan:Plan,watch:CommitWatch,generation:Generation,rows:Vec<Row>,initial:bool}
impl Subscription{
    pub fn subscribe(db:Database,plan:Plan)->Result<Self,SubscriptionError>{
        let dep=match plan.access(){Access::Point(k)=>WatchKey::Point(k.clone()),Access::Prefix(p)=>WatchKey::Prefix(p.clone()),Access::FullScan=>WatchKey::All};
        let(snapshot,watch)=db.watch(vec![dep])?;
        let rows=execute(&snapshot,&plan).map_err(TxnError::from)?;
        Ok(Self{db,plan,watch,generation:snapshot.generation(),rows,initial:true})
    }
    fn initial_event(&mut self)->Option<QueryEvent>{
        if !self.initial{return None}self.initial=false;
        Some(QueryEvent::Snapshot{generation:self.generation,rows:self.rows.clone()})
    }
    fn refresh(&mut self)->Result<Option<QueryEvent>,SubscriptionError>{
        let snapshot=self.db.snapshot()?;
        let to=snapshot.generation();if to==self.generation{return Ok(None)}
        // A retention gap is conservative: provide a complete replacement.
        let feed=self.db.changes_since(self.generation)?;
        let reset=matches!(&feed,ChangeFeed::ResetRequired{..});
        // Unbounded raw predicates are maintained incrementally. Limited
        // queries reexecute because an unseen row may enter the top-k window.
        let rows=match feed{
            ChangeFeed::Batches(batches) if self.plan.query().limit.is_none()=>{
                let mut rows:std::collections::BTreeMap<_,_>=self.rows.iter().cloned().collect();
                for batch in batches.into_iter().filter(|b|b.generation<=to){
                    for change in batch.changes{
                        if let Some(value)=change.after.filter(|v|self.plan.query().predicate.matches(&change.key,v)){
                            rows.insert(change.key,value);
                        }else{rows.remove(&change.key);}
                    }
                }
                rows.into_iter().collect()
            }
            _=>execute(&snapshot,&self.plan).map_err(TxnError::from)?,
        };
        let from=self.generation;let changes=diff(&self.rows,&rows);self.rows=rows;self.generation=to;
        Ok(Some(if reset{QueryEvent::ResetRequired{generation:to,rows:self.rows.clone()}}else{QueryEvent::Delta(Delta{from,to,changes})}))
    }
    pub fn try_next(&mut self)->Result<Option<QueryEvent>,SubscriptionError>{
        if let Some(event)=self.initial_event(){return Ok(Some(event))}
        match self.watch.try_wait(){Ok(())=>self.refresh(),Err(TryRecvError::Empty)=>Ok(None),Err(TryRecvError::Disconnected)=>Err(SubscriptionError::Closed)}
    }
    pub fn recv(&mut self)->Result<QueryEvent,SubscriptionError>{
        if let Some(event)=self.initial_event(){return Ok(event)}
        loop{self.watch.wait().map_err(|_|SubscriptionError::Closed)?;if let Some(event)=self.refresh()?{return Ok(event)}}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use calamus_plan::{Expr,Query,plan};
    #[test]
    fn commit_push_is_predicate_aware_and_coalesced(){
        let db=Database::default();let mut sub=Subscription::subscribe(db.clone(),plan(Query{predicate:Expr::KeyPrefix(b"a".to_vec()),limit:Some(1)})).unwrap();
        let mut tx=db.begin().unwrap();tx.put(b"a2".to_vec(),vec![2]).unwrap();tx.commit().unwrap();
        assert!(matches!(sub.recv().unwrap(),QueryEvent::Snapshot{generation:Generation(0),..}));
        assert!(matches!(sub.recv().unwrap(),QueryEvent::Delta(Delta{to:Generation(1),..})));
        let mut tx=db.begin().unwrap();tx.put(b"z".to_vec(),vec![9]).unwrap();tx.commit().unwrap();assert!(sub.try_next().unwrap().is_none());
        for i in 0..3u8{let mut tx=db.begin().unwrap();tx.put(b"a1".to_vec(),vec![i]).unwrap();tx.commit().unwrap();}
        let QueryEvent::Delta(d)=sub.recv().unwrap() else{panic!("delta")};assert_eq!(d.from,Generation(1));assert_eq!(d.to,Generation(5));assert_eq!(d.changes.len(),2);
        assert!(sub.try_next().unwrap().is_none());
        let mut tx=db.begin().unwrap();tx.put(b"a0".to_vec(),vec![0]).unwrap();tx.abort();assert!(sub.try_next().unwrap().is_none());
    }
}
