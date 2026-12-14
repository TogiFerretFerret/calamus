//! Commit invalidation registry. Registration and snapshot acquisition share
//! the publication mutex. Bounded mailboxes coalesce notifications.
use crate::{Database,Snapshot,TxnError,Key};
use std::{collections::{BTreeMap,BTreeSet},sync::{Arc,Weak,mpsc::{self,Receiver,SyncSender}}};
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum WatchKey{All,Point(Key),Prefix(Key),Range{lower:Key,upper:Option<Key>}}
impl WatchKey{
    fn matches(&self,k:&[u8])->bool{match self{Self::All=>true,Self::Point(p)=>k==p,Self::Prefix(p)=>k.starts_with(p),Self::Range{lower,upper}=>k>=lower.as_slice()&&upper.as_deref().is_none_or(|u|k<u)}}
}
struct Entry{deps:Vec<WatchKey>,sender:SyncSender<()>,alive:Weak<()>}
#[derive(Default)]
pub(crate) struct Registry{entries:BTreeMap<u64,Entry>,points:BTreeMap<Key,BTreeSet<u64>>,prefixes:BTreeMap<Key,BTreeSet<u64>>,broad:BTreeSet<u64>,next:u64}
impl Registry{
    fn register(&mut self,deps:Vec<WatchKey>)->CommitWatch{
        self.prune();
        let(sender,receiver)=mpsc::sync_channel(1);
        let alive=Arc::new(());
        let id=self.next;self.next=self.next.checked_add(1).expect("subscription identifier exhausted");
        for dep in &deps{match dep{WatchKey::Point(k)=>{self.points.entry(k.clone()).or_default().insert(id);},WatchKey::Prefix(k)=>{self.prefixes.entry(k.clone()).or_default().insert(id);},_=>{self.broad.insert(id);}}}
        self.entries.insert(id,Entry{deps,sender,alive:Arc::downgrade(&alive)});
        CommitWatch{receiver,_alive:alive}
    }
    fn prune(&mut self){
        self.entries.retain(|_,e|e.alive.strong_count()!=0);
        self.points.retain(|_,ids|{ids.retain(|id|self.entries.contains_key(id));!ids.is_empty()});
        self.prefixes.retain(|_,ids|{ids.retain(|id|self.entries.contains_key(id));!ids.is_empty()});
        self.broad.retain(|id|self.entries.contains_key(id));
    }
    pub fn notify(&mut self,keys:&BTreeSet<Key>){
        let mut ids=BTreeSet::<u64>::new();
        for k in keys{
            if let Some(points)=self.points.get(k){ids.extend(points.iter().copied());}
            for n in 0..=k.len(){if let Some(prefixes)=self.prefixes.get(&k[..n]){ids.extend(prefixes.iter().copied());}}
        }
        for id in &self.broad{if let Some(e)=self.entries.get(id)&&keys.iter().any(|k|e.deps.iter().any(|d|d.matches(k))){ids.insert(*id);}}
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
        let snapshot=state.current.clone();let watch=state.watchers.register(deps);
        Ok((snapshot,watch))
    }
}
