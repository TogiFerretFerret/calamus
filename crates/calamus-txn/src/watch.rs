//! Commit invalidation registry. Registration and snapshot acquisition share
//! the publication mutex. Bounded mailboxes coalesce notifications.
use crate::{Database,Snapshot,TxnError,Key};
use std::{collections::{BTreeMap,BTreeSet},sync::{Arc,Weak,mpsc::{self,Receiver,SyncSender}}};
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum WatchKey{All,Point(Key),Prefix(Key),Range{lower:Key,upper:Option<Key>}}

struct Entry{deps:Vec<WatchKey>,sender:SyncSender<()>,alive:Weak<()>}
#[derive(Default)]
pub(crate) struct Registry{entries:BTreeMap<u64,Entry>,points:BTreeMap<Key,BTreeSet<u64>>,prefixes:BTreeMap<Key,BTreeSet<u64>>,broad:BTreeSet<u64>,ranges:Option<Box<Interval>>,next:u64}
impl Registry{
    fn register(&mut self,deps:Vec<WatchKey>)->Result<CommitWatch,TxnError>{
        self.prune();
        if self.entries.len()>=65536||deps.len()>128{return Err(TxnError::SubscriptionLimit)}
        if deps.iter().any(|d|matches!(d,WatchKey::Range{lower,upper:Some(upper)} if lower>=upper)){return Err(TxnError::InvalidRange)}
        let(sender,receiver)=mpsc::sync_channel(1);
        let alive=Arc::new(());
        let id=self.next;self.next=self.next.checked_add(1).ok_or(TxnError::SubscriptionLimit)?;
        for dep in &deps{match dep{WatchKey::Point(k)=>{self.points.entry(k.clone()).or_default().insert(id);},WatchKey::Prefix(k)=>{self.prefixes.entry(k.clone()).or_default().insert(id);},WatchKey::All=>{self.broad.insert(id);},WatchKey::Range{..}=>{}}}
        self.entries.insert(id,Entry{deps,sender,alive:Arc::downgrade(&alive)});
        self.rebuild_ranges();
        Ok(CommitWatch{receiver,_alive:alive})
    }
    fn prune(&mut self){
        let old=self.entries.len();
        self.entries.retain(|_,e|e.alive.strong_count()!=0);
        if old==self.entries.len(){return}
        self.points.retain(|_,ids|{ids.retain(|id|self.entries.contains_key(id));!ids.is_empty()});
        self.prefixes.retain(|_,ids|{ids.retain(|id|self.entries.contains_key(id));!ids.is_empty()});
        self.broad.retain(|id|self.entries.contains_key(id));self.rebuild_ranges();
    }
    fn rebuild_ranges(&mut self){let mut ranges:Vec<_>=self.entries.iter().flat_map(|(&id,e)|e.deps.iter().filter_map(move|d|if let WatchKey::Range{lower,upper}=d{Some((lower.clone(),upper.clone(),id))}else{None})).collect();ranges.sort();self.ranges=Interval::build(&ranges);}
    pub fn notify(&mut self,keys:&BTreeSet<Key>){
        let mut ids=BTreeSet::<u64>::new();
        for k in keys{
            if let Some(points)=self.points.get(k){ids.extend(points.iter().copied());}
            for n in 0..=k.len(){if let Some(prefixes)=self.prefixes.get(&k[..n]){ids.extend(prefixes.iter().copied());}}
            if let Some(root)=&self.ranges{root.query(k,&mut ids);}
        }
        if !keys.is_empty(){ids.extend(self.broad.iter().copied());}
        for id in ids{if let Some(e)=self.entries.get(&id){let _=e.sender.try_send(());}}
        self.prune();
    }
}
pub struct CommitWatch{receiver:Receiver<()>,_alive:Arc<()>}
impl CommitWatch{
    pub fn wait(&self)->Result<(),mpsc::RecvError>{self.receiver.recv()}
    pub fn try_wait(&self)->Result<(),mpsc::TryRecvError>{self.receiver.try_recv()}
    pub fn wait_timeout(&self,timeout:std::time::Duration)->Result<(),mpsc::RecvTimeoutError>{self.receiver.recv_timeout(timeout)}
}
impl Database{
    pub fn watch(&self,deps:Vec<WatchKey>)->Result<(Snapshot,CommitWatch),TxnError>{
        let mut state=self.state.lock().map_err(|_|TxnError::Poisoned)?;
        state.current.tree.ensure_usable()?;
        let snapshot=state.current.clone();let watch=state.watchers.register(deps)?;
        Ok((snapshot,watch))
    }
}

type RangeEntry=(Key,Option<Key>,u64);
struct Interval{lower:Key,upper:Option<Key>,maximum:Option<Key>,id:u64,left:Option<Box<Self>>,right:Option<Box<Self>>}
impl Interval{
    fn build(entries:&[RangeEntry])->Option<Box<Self>>{
        if entries.is_empty(){return None}
        let m=entries.len()/2;let(lower,upper,id)=entries[m].clone();let left=Self::build(&entries[..m]);let right=Self::build(&entries[m+1..]);let mut maximum=upper.clone();
        for child in [&left,&right].into_iter().flatten(){maximum=match (maximum,&child.maximum){(Some(a),Some(b))=>Some(a.max(b.clone())),_=>None};}
        Some(Box::new(Self{lower,upper,maximum,id,left,right}))
    }
    fn query(&self,key:&[u8],out:&mut BTreeSet<u64>){
        if self.maximum.as_deref().is_some_and(|end|end<=key){return}
        if let Some(left)=&self.left{left.query(key,out);}
        if self.lower.as_slice()<=key{
            if self.upper.as_deref().is_none_or(|end|key<end){out.insert(self.id);}
            if let Some(right)=&self.right{right.query(key,out);}
        }
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn interval_tree_matches_linear_oracle(){
        let mut entries=Vec::new();for i in 0..50u8{entries.push((vec![i],if i%7==0{None}else{Some(vec![i+5])},u64::from(i)));}
        let root=Interval::build(&entries).unwrap();
        for key in 0..60u8{let mut actual=BTreeSet::new();root.query(&[key],&mut actual);let expected=entries.iter().filter(|(a,b,_)|a.as_slice()<=&[key]&&b.as_deref().is_none_or(|v|&[key][..]<v)).map(|(_,_,id)|*id).collect();assert_eq!(actual,expected);}
    }
}
