//! Recover both COW roots with one validated-subtree memo. Shared immutable
//! subtrees are parsed only once, but each checkpoint's bounds are verified.
use crate::{Store,TreeError,Checkpoint,PageId,Generation,Node,Cell,Key};
use std::collections::{BTreeMap,BTreeSet};
#[derive(Clone)]
pub(crate) struct Summary{min:Key,max:Key,count:usize,level:u16,max_page:PageId,max_epoch:Generation}
impl Store{
    pub(crate) fn validate_recovery_root(&self,checkpoint:Checkpoint,memo:&mut BTreeMap<PageId,Summary>,marked:&mut BTreeSet<PageId>)->Result<(),TreeError>{
        let Some(root)=checkpoint.root else{return Ok(())};
        let s=self.validate_subtree(root,None,memo,marked)?;
        if s.count!=checkpoint.len{return Err(TreeError::Corrupt("superblock count mismatch"))}
        if s.max_page>=checkpoint.next_page||s.max_epoch>=checkpoint.next_epoch{return Err(TreeError::Corrupt("page exceeds checkpoint allocation bounds"))}
        Ok(())
    }
    fn validate_subtree(&self,id:PageId,expected:Option<u16>,memo:&mut BTreeMap<PageId,Summary>,marked:&mut BTreeSet<PageId>)->Result<Summary,TreeError>{
        if let Some(s)=memo.get(&id){
            if expected.is_some_and(|level|level!=s.level){return Err(TreeError::Corrupt("child level mismatch"))}
            return Ok(s.clone())
        }
        let (header,bytes)=self.raw(id)?;
        let node=Node::decode(header.kind,&bytes,id,self.max_entry())?;
        let level=node.level();
        if expected.is_some_and(|expected|expected!=level){return Err(TreeError::Corrupt("child level mismatch"))}
        let mut s=Summary{min:node.min().ok_or(TreeError::Corrupt("empty node"))?.clone(),max:Vec::new(),count:0,level,max_page:id,max_epoch:header.generation};
        marked.insert(id);
        match node{
            Node::Leaf(rows)=>{
                s.count=rows.len();s.max=rows.last().unwrap().0.clone();
                for (_,cell) in rows{if let Cell::Overflow{head,len}=cell{
                    // Validate and account the overflow chain in one pass.
                    let mut remaining=len;let mut next=head;let mut seen=BTreeSet::new();
                    while remaining>0{
                        if !seen.insert(next){return Err(TreeError::Corrupt("overflow cycle"))}
                        let (h,b)=self.raw(next)?;
                        let count=remaining.min(self.capacity-8);
                        if h.kind!=crate::node::OVERFLOW||b.len()!=count+8{return Err(TreeError::Corrupt("invalid overflow page"))}
                        marked.insert(next);s.max_page=s.max_page.max(next);s.max_epoch=s.max_epoch.max(h.generation);
                        remaining-=count;next=PageId(u64::from_le_bytes(b[..8].try_into().unwrap()));
                        if (remaining==0)!=(next.0==0){return Err(TreeError::Corrupt("invalid overflow termination"))}
                    }
                }}
            }
            Node::Branch{children,..}=>{
                for child in children{
                    let c=self.validate_subtree(child.id,Some(level-1),memo,marked)?;
                    if c.min!=child.min||(s.count!=0&&s.max>=c.min){return Err(TreeError::Corrupt("child separator or overlap"))}
                    s.max=c.max;s.count=s.count.checked_add(c.count).ok_or(TreeError::AddressExhausted)?;
                    s.max_page=s.max_page.max(c.max_page);s.max_epoch=s.max_epoch.max(c.max_epoch);
                }
            }
        }
        memo.insert(id,s.clone());Ok(s)
    }
}
