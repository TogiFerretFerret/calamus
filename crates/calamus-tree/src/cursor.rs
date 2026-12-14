use crate::{Row,Tree,TreeError,node::{Node,child_index}};
use std::sync::Arc;

/// Snapshot cursor with shared immutable nodes; avoids cloning whole pages.
pub struct Cursor{
    tree:Tree,lower:Option<Vec<u8>>,prefix:Option<Vec<u8>>,
    stack:Vec<(Arc<Node>,usize)>,leaf:Option<Arc<Node>>,offset:usize,started:bool,done:bool,
}
impl Cursor{
    pub(crate) fn new(tree:Tree,lower:Option<Vec<u8>>,prefix:Option<Vec<u8>>)->Self{
        Self{tree,lower,prefix,stack:Vec::new(),leaf:None,offset:0,started:false,done:false}
    }
    fn descend(&mut self,mut node:Arc<Node>,seek:bool)->Result<(),TreeError>{
        loop{match node.as_ref(){
            Node::Leaf(rows)=>{
                self.offset=if seek{self.lower.as_ref().map_or(0,|lower|rows.partition_point(|(key,_)|key<lower))}else{0};
                self.leaf=Some(node);return Ok(())
            }
            Node::Branch{level,children}=>{
                let i=if seek{self.lower.as_ref().map_or(0,|lower|child_index(children,lower))}else{0};
                let child=children.get(i).ok_or(TreeError::Corrupt("empty branch"))?;
                let next=self.tree.store.read_child_shared(child,*level-1)?;
                self.stack.push((node,i+1));node=next;
            }
        }}
    }
    fn advance(&mut self)->Result<Option<Row>,TreeError>{
        if !self.started{self.started=true;if let Some(id)=self.tree.root{let node=self.tree.store.read_shared(id)?;self.descend(node,true)?;}else{return Ok(None)}}
        loop{
            if let Some(leaf)=&self.leaf{
                let Node::Leaf(rows)=leaf.as_ref() else{unreachable!()};
                if let Some((key,cell))=rows.get(self.offset){
                    self.offset+=1;
                    if self.prefix.as_ref().is_some_and(|p|!key.starts_with(p)){return Ok(None)}
                    return Ok(Some((key.clone(),self.tree.store.value(cell)?)))
                }
            }
            let Some((parent,index))=self.stack.last_mut() else{return Ok(None)};
            let Node::Branch{level,children}=parent.as_ref() else{unreachable!()};
            if let Some(child)=children.get(*index){*index+=1;let node=self.tree.store.read_child_shared(child,*level-1)?;self.descend(node,false)?;}
            else{self.stack.pop();}
        }
    }
}
impl Iterator for Cursor{
    type Item=Result<Row,TreeError>;
    fn next(&mut self)->Option<Self::Item>{
        if self.done{return None}
        match self.advance(){Ok(Some(row))=>Some(Ok(row)),Ok(None)=>{self.done=true;None},Err(error)=>{self.done=true;Some(Err(error))}}
    }
}
impl std::iter::FusedIterator for Cursor{}
