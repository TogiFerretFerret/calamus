//! Two-collection optimizer: select a persistent probe when the right
//! query is unrestricted and the left side is small; otherwise hash join.
use crate::{ManagedCollection,ManagedError,Transaction,ProjectedRow,row_bytes,codec::Codec,schema::Record,plan::TypedQuery,exec::{self,JoinKind,RelError}};
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum JoinStrategy{PersistentIndex,Hash,Merge}
#[derive(Debug)]
pub enum JoinError<A,B>{Left(ManagedError<A>),Right(ManagedError<B>),Relational(RelError),InvalidColumn,Budget}
pub struct JoinQuery<'a,L:Record,R:Record>{pub left:&'a TypedQuery<L>,pub right:&'a TypedQuery<R>,pub left_column:usize,pub right_column:usize,pub max_rows:usize,pub max_bytes:usize}
type JoinResult<A,B>=Result<(JoinStrategy,Vec<ProjectedRow>),JoinError<A,B>>;
pub fn join_collections<L:Record,R:Record,A:Codec<L>,B:Codec<R>>(tx:&Transaction,left:&ManagedCollection<L,A>,right:&ManagedCollection<R,B>,q:&JoinQuery<'_,L,R>)->JoinResult<A::Error,B::Error>{
    let l=left.project(tx,q.left).map_err(JoinError::Left)?;
    let names:Vec<_>=if q.right.spec().projection.is_empty(){right.descriptor().schema.fields.iter().map(|f|f.name.clone()).collect()}else{q.right.spec().projection.clone()};
    let field=names.get(q.right_column).ok_or(JoinError::InvalidColumn)?;
    if l.len()>q.max_rows||l.iter().any(|r|r.get(q.left_column).is_none()){return Err(JoinError::Budget)}
    let mut bytes=l.iter().fold(0usize,|n,r|n.saturating_add(row_bytes(r)));if bytes>q.max_bytes{return Err(JoinError::Budget)}
    let unrestricted=matches!(q.right.spec().predicate,crate::expr::Predicate::True)&&!q.right.spec().distinct&&q.right.spec().limit.is_none()&&q.right.spec().order.is_empty();
    if unrestricted&&l.len()<=64 && let Some(index)=right.descriptor().schema.indexes.iter().find(|i|i.fields.first()==Some(field)){
        let rows=right.index_join(tx,&l,q.left_column,&index.name,&names,q.max_rows).map_err(JoinError::Right)?;
        if rows.iter().fold(bytes,|n,r|n.saturating_add(row_bytes(r)))>q.max_bytes{return Err(JoinError::Budget)}
        return Ok((JoinStrategy::PersistentIndex,rows))
    }
    let r=right.project(tx,q.right).map_err(JoinError::Right)?;
    bytes=r.iter().fold(bytes,|n,r|n.saturating_add(row_bytes(r)));if bytes>q.max_bytes{return Err(JoinError::Budget)}
    let kind=if l.len().saturating_add(r.len())>4096{JoinKind::Merge}else{JoinKind::Hash};
    let rows=exec::join_budgeted(&l,&r,q.left_column,q.right_column,kind,q.max_rows,q.max_bytes-bytes).map_err(JoinError::Relational)?;
    Ok((if kind==JoinKind::Merge{JoinStrategy::Merge}else{JoinStrategy::Hash},rows))
}
