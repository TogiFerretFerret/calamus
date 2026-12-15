//! Bounded dynamic programming for connected left-deep equijoin graphs.
#[derive(Clone,Debug)]
pub struct RelationEstimate{pub rows:u64,pub distinct:Vec<u64>}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct JoinEdge{pub left:usize,pub left_column:usize,pub right:usize,pub right_column:usize}
#[derive(Clone,Debug,PartialEq)]
pub struct JoinOrder{pub sources:Vec<usize>,pub estimated_rows:f64,pub cost:f64}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum JoinOrderError{Invalid,Disconnected}
pub fn optimize_join_order(relations:&[RelationEstimate],edges:&[JoinEdge])->Result<JoinOrder,JoinOrderError>{
    let n=relations.len();
    if n==0||n>12||edges.iter().any(|e|e.left>=n||e.right>=n||e.left==e.right||e.left_column>=relations[e.left].distinct.len()||e.right_column>=relations[e.right].distinct.len()){return Err(JoinOrderError::Invalid)}
    let mut dp:Vec<Option<JoinOrder>>=vec![None;1<<n];
    for (i,r) in relations.iter().enumerate(){dp[1<<i]=Some(JoinOrder{sources:vec![i],estimated_rows:r.rows as f64,cost:r.rows as f64});}
    for mask in 1..(1<<n){
        let Some(previous)=dp[mask].clone() else{continue};
        for (next,r) in relations.iter().enumerate(){
            if mask&(1<<next)!=0{continue}
            let mut selectivity=1.0;let mut connected=false;
            for e in edges{
                if (e.left==next&&mask&(1<<e.right)!=0)||(e.right==next&&mask&(1<<e.left)!=0){
                    connected=true;selectivity/=relations[e.left].distinct[e.left_column].max(relations[e.right].distinct[e.right_column]).max(1) as f64;
                }
            }
            if !connected{continue}
            let rows=previous.estimated_rows*r.rows as f64*selectivity;
            let cost=previous.cost+r.rows as f64+rows;
            let target=mask|(1<<next);
            if dp[target].as_ref().is_none_or(|p|cost<p.cost){
                let mut sources=previous.sources.clone();sources.push(next);
                dp[target]=Some(JoinOrder{sources,estimated_rows:rows,cost});
            }
        }
    }
    dp.pop().flatten().ok_or(JoinOrderError::Disconnected)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn chooses_selective_connected_plan(){
        let r=[RelationEstimate{rows:10000,distinct:vec![10000]},RelationEstimate{rows:10,distinct:vec![10]},RelationEstimate{rows:2,distinct:vec![2]}];
        let edges=[JoinEdge{left:0,left_column:0,right:1,right_column:0},JoinEdge{left:1,left_column:0,right:2,right_column:0}];
        let p=optimize_join_order(&r,&edges).unwrap();assert_eq!(p.sources[2],0);
    }
}
