//! Commit invalidation registry. Registration and snapshot acquisition share
//! the publication mutex. Bounded mailboxes coalesce notifications.
use crate::{Database,Snapshot,TxnError,Key};
use std::{collections::BTreeSet,sync::{Arc,Weak,mpsc::{self,Receiver,SyncSender,TrySendError}}};
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum WatchKey{All,Point(Key),Prefix(Key),Range{lower:Key,upper:Option<Key>}}
impl WatchKey{
    fn matches(&self,k:&[u8])->bool{match self{Self::All=>true,Self::Point(p)=>k==p,Self::Prefix(p)=>k.starts_with(p),Self::Range{lower,upper}=>k>=lower.as_slice()&&upper.as_deref().is_none_or(|u|k<u)}}
}
struct Entry{deps:Vec<WatchKey>,sender:SyncSender<()>,alive:Weak<()>}
#[derive(Default)]
pub(crate) struct Registry{entries:Vec<Entry>}
impl Registry{
    fn register(&mut self,deps:Vec<WatchKey>)->CommitWatch{
        self.entries.retain(|e|e.alive.strong_count()!=0);
        let(sender,receiver)=mpsc::sync_channel(1);
        let alive=Arc::new(());
        self.entries.push(Entry{deps,sender,alive:Arc::downgrade(&alive)});
        CommitWatch{receiver,_alive:alive}
    }
    pub fn notify(&mut self,keys:&BTreeSet<Key>){
        self.entries.retain(|e|{
            if e.alive.strong_count()==0{return false}
            if keys.iter().any(|k|e.deps.iter().any(|d|d.matches(k))){
                !matches!(e.sender.try_send(()),Err(TrySendError::Disconnected(())))
            }else{true}
        });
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
