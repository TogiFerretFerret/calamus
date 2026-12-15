//! Callback-driven operators with explicit owned-payload accounting.
use crate::{Relation,RelError};
use calamus_schema::Scalar;
use calamus_plan::{JoinEdge,JoinOrder};
use std::collections::BTreeMap;
#[derive(Clone,Copy,Debug)]
pub struct MemoryBudget{pub bytes:usize,pub rows:usize}
fn cost(row:&[Scalar])->usize{row.iter().fold(std::mem::size_of::<Vec<Scalar>>(),|n,v|n.saturating_add(v.memory_bytes()))}
/// Build a borrowed right-side index and stream joined rows; output is not retained.
pub fn stream_equijoin(left:impl IntoIterator<Item=Vec<Scalar>>,right:&Relation,l:usize,r:usize,budget:MemoryBudget,mut visit:impl FnMut(Vec<Scalar>)->Result<bool,RelError>)->Result<(),RelError>{
    let mut index=BTreeMap::<&Scalar,Vec<&Vec<Scalar>>>::new();let mut bytes=0usize;
    if right.len()>budget.rows{return Err(RelError::Budget)}
    for row in right{
        let key=row.get(r).ok_or(RelError::InvalidColumn)?;
        bytes=bytes.saturating_add(64+std::mem::size_of::<usize>());
        if bytes>budget.bytes{return Err(RelError::Budget)}
        index.entry(key).or_default().push(row);
    }
    let mut emitted=0;
    for a in left{
        let key=a.get(l).ok_or(RelError::InvalidColumn)?;
        if bytes.saturating_add(cost(&a))>budget.bytes{return Err(RelError::Budget)}
        if let Some(rows)=index.get(key){for b in rows{
            if emitted>=budget.rows||bytes.saturating_add(cost(&a)).saturating_add(cost(b))>budget.bytes{return Err(RelError::Budget)}
            let mut out=a.clone();out.extend(b.iter().cloned());emitted+=1;
            if !visit(out)?{return Ok(())}
        }}
    }
    Ok(())
}
/// Execute every equality edge (including cycle-closing residuals) and return
/// columns in input-source order. No Cartesian products are introduced.
pub fn execute_multiway(inputs:&[Relation],edges:&[JoinEdge],order:&JoinOrder,budget:MemoryBudget)->Result<Relation,RelError>{
    let n=inputs.len();if n==0||order.sources.len()!=n{return Err(RelError::InvalidColumn)}
    let mut widths=Vec::new();
    for rows in inputs{let width=rows.first().map_or(0,Vec::len);if rows.iter().any(|r|r.len()!=width){return Err(RelError::InvalidColumn)}widths.push(width);}
    if inputs.iter().any(Vec::is_empty){return Ok(Vec::new())}
    if edges.iter().any(|e|e.left>=n||e.right>=n||e.left==e.right||e.left_column>=widths[e.left]||e.right_column>=widths[e.right]){return Err(RelError::InvalidColumn)}
    let mut offsets=vec![None;n];let mut width=0usize;let mut current=Vec::new();
    for (i,&source) in order.sources.iter().enumerate(){
        if source>=n||offsets[source].is_some(){return Err(RelError::InvalidColumn)}
        if i==0{
            if inputs[source].len()>budget.rows||inputs[source].iter().fold(0usize,|n,r|n.saturating_add(cost(r)))>budget.bytes{return Err(RelError::Budget)}
            current=inputs[source].clone();
        }else{
            let links:Vec<_>=edges.iter().filter_map(|e|{
                if e.left==source{offsets[e.right].map(|o:usize|(o+e.right_column,e.left_column))}
                else if e.right==source{offsets[e.left].map(|o:usize|(o+e.left_column,e.right_column))}
                else{None}
            }).collect();
            let &(l,r)=links.first().ok_or(RelError::InvalidColumn)?;
            let old_bytes=current.iter().fold(0usize,|n,r|n.saturating_add(cost(r)));
            let remaining=budget.bytes.checked_sub(old_bytes).ok_or(RelError::Budget)?;
            let mut out=Vec::new();let mut bytes=0usize;
            stream_equijoin(current,&inputs[source],l,r,MemoryBudget{bytes:remaining,rows:budget.rows},|row|{
                if links.iter().all(|&(a,b)|row[a]==row[width+b]){
                    bytes=bytes.saturating_add(cost(&row));if bytes>remaining{return Err(RelError::Budget)}out.push(row);
                }Ok(true)
            })?;
            current=out;
        }
        offsets[source]=Some(width);width+=widths[source];
    }
    Ok(current.into_iter().map(|row|offsets.iter().zip(widths.iter()).flat_map(|(o,&w)|row[o.unwrap()..o.unwrap()+w].iter().cloned()).collect()).collect())
}
#[cfg(test)]
mod tests{
    use super::*;use calamus_plan::{RelationEstimate,optimize_join_order};
    #[test]fn multiway_residuals_and_streaming(){
        let inputs=vec![vec![vec![Scalar::I64(1)]],vec![vec![Scalar::I64(1),Scalar::I64(2)]],vec![vec![Scalar::I64(2)],vec![Scalar::I64(3)]]];
        let edges=[JoinEdge{left:0,left_column:0,right:1,right_column:0},JoinEdge{left:1,left_column:1,right:2,right_column:0}];
        let estimates=[RelationEstimate{rows:1,distinct:vec![1]},RelationEstimate{rows:1,distinct:vec![1,1]},RelationEstimate{rows:2,distinct:vec![2]}];
        let p=optimize_join_order(&estimates,&edges).unwrap();
        assert_eq!(execute_multiway(&inputs,&edges,&p,MemoryBudget{bytes:10000,rows:10}).unwrap(),vec![vec![Scalar::I64(1),Scalar::I64(1),Scalar::I64(2),Scalar::I64(2)]]);
    }
}
