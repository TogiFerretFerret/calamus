//! Bounded immutable decoded-node cache. Physical page reuse invalidates
//! the corresponding shard before device writes. Root pins protect readers.
use crate::{Node,PageId,TreeError};
use std::{collections::{HashMap,VecDeque},sync::{Arc,Mutex}};
const SHARDS:usize=16;
const PER_SHARD:usize=64;
#[derive(Default)]
struct Shard{nodes:HashMap<PageId,Arc<Node>>,fifo:VecDeque<PageId>}
pub(crate) struct Cache{shards:Vec<Mutex<Shard>>}
impl Cache{
    pub fn new()->Self{Self{shards:(0..SHARDS).map(|_|Mutex::new(Shard::default())).collect()}}
    fn shard(&self,id:PageId)->&Mutex<Shard>{&self.shards[(id.0%SHARDS as u64) as usize]}
    pub fn read(&self,id:PageId,load:impl FnOnce()->Result<Node,TreeError>)->Result<Arc<Node>,TreeError>{
        let mut s=self.shard(id).lock().map_err(|_|TreeError::Poisoned)?;
        if let Some(node)=s.nodes.get(&id){return Ok(Arc::clone(node))}
        let node=Arc::new(load()?);
        if s.nodes.len()>=PER_SHARD && let Some(old)=s.fifo.pop_front(){s.nodes.remove(&old);}
        s.fifo.push_back(id);s.nodes.insert(id,Arc::clone(&node));Ok(node)
    }
    pub fn invalidate_and(&self,id:PageId,write:impl FnOnce()->Result<(),TreeError>)->Result<(),TreeError>{
        let mut s=self.shard(id).lock().map_err(|_|TreeError::Poisoned)?;
        if s.nodes.remove(&id).is_some(){s.fifo.retain(|&p|p!=id);}
        write()
    }
    pub fn clear(&self)->Result<(),TreeError>{for s in &self.shards{*s.lock().map_err(|_|TreeError::Poisoned)?=Shard::default();}Ok(())}
}
