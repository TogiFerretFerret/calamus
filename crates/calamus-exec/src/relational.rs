//! Bounded materialized relational operators over scalar projections.
use calamus_schema::Scalar;
use std::collections::BTreeMap;
pub type Relation=Vec<Vec<Scalar>>;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum RelError{InvalidColumn,Budget,Overflow}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum JoinKind{Hash,Merge,Index}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Aggregate{Count,SumI64(usize),Min(usize),Max(usize)}
fn push(out:&mut Relation,row:Vec<Scalar>,budget:usize)->Result<(),RelError>{if out.len()>=budget{return Err(RelError::Budget)}out.push(row);Ok(())}
pub fn join(left:&Relation,right:&Relation,l:usize,r:usize,kind:JoinKind,budget:usize)->Result<Relation,RelError>{join_budgeted(left,right,l,r,kind,budget,usize::MAX)}

pub fn join_budgeted(left:&Relation,right:&Relation,l:usize,r:usize,kind:JoinKind,budget:usize,max_bytes:usize)->Result<Relation,RelError>{
    if left.len()>budget||right.len()>budget{return Err(RelError::Budget)}
    if left.iter().any(|row|row.get(l).is_none())||right.iter().any(|row|row.get(r).is_none()){return Err(RelError::InvalidColumn)}
    let mut out=Vec::new();let mut bytes=0usize;
    let mut emit=|row:Vec<Scalar>|{bytes=row.iter().fold(bytes.saturating_add(std::mem::size_of::<Vec<Scalar>>()),|n,s|n.saturating_add(s.memory_bytes()));if bytes>max_bytes{return Err(RelError::Budget)}push(&mut out,row,budget)};
    match kind{
        JoinKind::Hash=>{
            let mut index=std::collections::HashMap::<Vec<u8>,Vec<&Vec<Scalar>>>::new();
            for row in right{let mut key=Vec::new();row[r].encode(&mut key);index.entry(key).or_default().push(row);}
            for a in left{let mut key=Vec::new();a[l].encode(&mut key);if let Some(rows)=index.get(&key){for b in rows{let mut v=a.clone();v.extend(b.iter().cloned());emit(v)?;}}}
        }
        JoinKind::Merge=>{
            let mut a:Vec<_>=left.iter().collect();let mut b:Vec<_>=right.iter().collect();a.sort_by(|x,y|x[l].cmp(&y[l]));b.sort_by(|x,y|x[r].cmp(&y[r]));
            let(mut i,mut j)=(0,0);
            while i<a.len()&&j<b.len(){match a[i][l].cmp(&b[j][r]){std::cmp::Ordering::Less=>i+=1,std::cmp::Ordering::Greater=>j+=1,std::cmp::Ordering::Equal=>{let end=j+b[j..].partition_point(|row|row[r]==b[j][r]);while i<a.len()&&a[i][l]==b[j][r]{for row in &b[j..end]{let mut v=a[i].clone();v.extend(row.iter().cloned());emit(v)?;}i+=1;}j=end;}}}
        }
        JoinKind::Index=>{
            let mut index=BTreeMap::<&Scalar,Vec<&Vec<Scalar>>>::new();for row in right{index.entry(&row[r]).or_default().push(row);}
            for a in left{if let Some(rows)=index.get(&a[l]){for b in rows{let mut v=a.clone();v.extend(b.iter().cloned());emit(v)?;}}}
        }
    }
    Ok(out)
}
pub fn aggregate(rows:&Relation,group:&[usize],ops:&[Aggregate],budget:usize)->Result<Relation,RelError>{
    if rows.len()>budget{return Err(RelError::Budget)}
    let mut groups=BTreeMap::<Vec<Scalar>,Vec<&Vec<Scalar>>>::new();
    if group.is_empty(){groups.insert(Vec::new(),Vec::new());}
    for row in rows{let key=group.iter().map(|&i|row.get(i).cloned().ok_or(RelError::InvalidColumn)).collect::<Result<Vec<_>,_>>()?;groups.entry(key).or_default().push(row);}
    let mut out=Vec::new();
    for (mut key,rows) in groups{
        for op in ops{let value=match *op{
            Aggregate::Count=>Scalar::U64(rows.len() as u64),
            Aggregate::SumI64(i)=>{let mut total=0i128;for row in &rows{match row.get(i){Some(Scalar::I64(v))=>total=total.checked_add(i128::from(*v)).ok_or(RelError::Overflow)?,Some(Scalar::Null)=>{},_=>return Err(RelError::InvalidColumn)}}Scalar::I64(i64::try_from(total).map_err(|_|RelError::Overflow)?)},
            Aggregate::Min(i)|Aggregate::Max(i)=>{let mut values=rows.iter().map(|row|row.get(i).cloned().ok_or(RelError::InvalidColumn)).collect::<Result<Vec<_>,_>>()?;if matches!(op,Aggregate::Min(_)){values.sort();}else{values.sort_by(|a,b|b.cmp(a));}values.into_iter().next().unwrap_or(Scalar::Null)}
        };key.push(value);}push(&mut out,key,budget)?;
    }Ok(out)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn joins_agree_and_aggregation_is_checked(){
        let left=vec![vec![Scalar::I64(1)],vec![Scalar::I64(2)],vec![Scalar::I64(2)]];
        let right=vec![vec![Scalar::I64(2),Scalar::String("x".into())],vec![Scalar::I64(1),Scalar::String("y".into())]];
        let mut expected=join(&left,&right,0,0,JoinKind::Hash,8).unwrap();expected.sort();
        for kind in [JoinKind::Merge,JoinKind::Index]{let mut actual=join(&left,&right,0,0,kind,8).unwrap();actual.sort();assert_eq!(actual,expected);}
        assert_eq!(aggregate(&left,&[0],&[Aggregate::Count,Aggregate::SumI64(0)],8).unwrap(),vec![vec![Scalar::I64(1),Scalar::U64(1),Scalar::I64(1)],vec![Scalar::I64(2),Scalar::U64(2),Scalar::I64(4)]]);
        assert_eq!(join(&left,&right,0,0,JoinKind::Hash,2),Err(RelError::Budget));
    }
}

/// Composable logical relational plan over named projected input relations.
#[derive(Clone,Debug)]
pub enum RelPlan{
    Input(usize),
    Join{left:Box<Self>,right:Box<Self>,left_column:usize,right_column:usize,kind:JoinKind},
    Aggregate{input:Box<Self>,group:Vec<usize>,ops:Vec<Aggregate>},
    Project{input:Box<Self>,columns:Vec<usize>},
    Distinct(Box<Self>),
    Limit{input:Box<Self>,count:usize},
}
pub fn execute_relation(plan:&RelPlan,inputs:&[Relation],budget:usize)->Result<Relation,RelError>{
    match plan{
        RelPlan::Input(i)=>{let rows=inputs.get(*i).ok_or(RelError::InvalidColumn)?;if rows.len()>budget{return Err(RelError::Budget)}Ok(rows.clone())}
        RelPlan::Join{left,right,left_column,right_column,kind}=>join(&execute_relation(left,inputs,budget)?,&execute_relation(right,inputs,budget)?,*left_column,*right_column,*kind,budget),
        RelPlan::Aggregate{input,group,ops}=>aggregate(&execute_relation(input,inputs,budget)?,group,ops,budget),
        RelPlan::Project{input,columns}=>execute_relation(input,inputs,budget)?.into_iter().map(|r|columns.iter().map(|&i|r.get(i).cloned().ok_or(RelError::InvalidColumn)).collect()).collect(),
        RelPlan::Distinct(input)=>{let mut seen=std::collections::BTreeSet::new();let mut rows=execute_relation(input,inputs,budget)?;rows.retain(|r|seen.insert(r.clone()));Ok(rows)}
        RelPlan::Limit{input,count}=>{let mut rows=execute_relation(input,inputs,budget)?;rows.truncate(*count);Ok(rows)}
    }
}
