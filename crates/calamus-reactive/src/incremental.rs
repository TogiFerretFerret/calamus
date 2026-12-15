//! Incremental relational maintenance keyed by stable primary IDs.
//! Only affected join buckets and aggregate groups are recomputed. Top-k
//! uses an ordered key set. Batch application is atomic on error.
use calamus_schema::Scalar;
use calamus_exec::{Aggregate,RelError,Relation};
use std::collections::{BTreeMap,BTreeSet};
type Id=Vec<u8>;
type Row=Vec<Scalar>;
type Bucket=BTreeMap<Id,Row>;
type Buckets=BTreeMap<Row,Bucket>;

#[derive(Clone,Debug)]
pub enum ViewSpec{
    Join{left_column:usize,right_column:usize},
    MultiJoin{columns:Vec<usize>},
    Aggregate{group:Vec<usize>,ops:Vec<Aggregate>},
    TopK{columns:Vec<usize>,descending:bool,k:usize},
}
#[derive(Clone,Debug)]
pub struct InputChange{pub source:usize,pub id:Id,pub after:Option<Row>}
#[derive(Clone,Copy,Debug,Default,Eq,PartialEq)]
pub struct ViewStats{pub input_rows:usize,pub output_rows:usize,pub touched_buckets:usize}
#[derive(Clone)]
pub struct IncrementalView{
    spec:ViewSpec,
    inputs:Vec<BTreeMap<Id,Row>>,
    buckets:Vec<Buckets>,
    aggregates:BTreeMap<Row,GroupState>,
    output:BTreeMap<Row,Relation>,
    ordered:BTreeSet<(Row,Id)>,
    max_rows:usize,
    max_bytes:usize,
    stats:ViewStats,
    input_bytes:usize,
    output_bytes:usize,
}
impl IncrementalView{
    pub fn new(spec:ViewSpec,max_rows:usize,max_bytes:usize)->Result<Self,RelError>{
        if max_rows==0||max_bytes==0{return Err(RelError::Budget)}
        let sources=spec.sources();if sources==0||sources>12{return Err(RelError::InvalidColumn)}
        let mut this=Self{spec,inputs:vec![BTreeMap::new();sources],buckets:vec![BTreeMap::new();sources],aggregates:BTreeMap::new(),output:Default::default(),ordered:Default::default(),max_rows,max_bytes,stats:ViewStats::default(),input_bytes:0,output_bytes:0};
        if matches!(&this.spec,ViewSpec::Aggregate{group,..} if group.is_empty()){this.refresh_bucket(&Vec::new())?;}
        this.check_budget()?;
        Ok(this)
    }
    pub fn stats(&self)->ViewStats{self.stats}
    fn key(&self,source:usize,row:&Row)->Result<Row,RelError>{
        let columns=match &self.spec{
            ViewSpec::Join{left_column,right_column}=>return row.get(if source==0{*left_column}else{*right_column}).cloned().map(|v|vec![v]).ok_or(RelError::InvalidColumn),
            ViewSpec::MultiJoin{columns}=>return row.get(columns[source]).cloned().map(|v|vec![v]).ok_or(RelError::InvalidColumn),
            ViewSpec::Aggregate{group,..}=>group,
            ViewSpec::TopK{columns,..}=>columns,
        };
        columns.iter().map(|&i|row.get(i).cloned().ok_or(RelError::InvalidColumn)).collect()
    }
    fn change(&mut self,c:InputChange,touched:&mut BTreeSet<Row>)->Result<(),RelError>{
        if c.source>=self.inputs.len(){return Err(RelError::InvalidColumn)}
        if let Some(old)=self.inputs[c.source].remove(&c.id){
            let key=self.key(c.source,&old)?;
            if matches!(self.spec,ViewSpec::TopK{..}){self.ordered.remove(&(key,c.id.clone()));}
            else if let ViewSpec::Aggregate{ops,..}=&self.spec{
                let group=self.aggregates.get_mut(&key).expect("aggregate group");group.update(ops,&old,false);if group.count==0{self.aggregates.remove(&key);}touched.insert(key);
            }else{
                let bucket=self.buckets[c.source].get_mut(&key).expect("indexed input");bucket.remove(&c.id);
                if bucket.is_empty(){self.buckets[c.source].remove(&key);}
                touched.insert(key);
            }
        }
        if let Some(row)=c.after{
            let key=self.key(c.source,&row)?;
            if matches!(self.spec,ViewSpec::TopK{..}){self.ordered.insert((key,c.id.clone()));}
            else if let ViewSpec::Aggregate{ops,..}=&self.spec{self.aggregates.entry(key.clone()).or_insert_with(||GroupState::new(ops)).update(ops,&row,true);touched.insert(key);}
            else{self.buckets[c.source].entry(key.clone()).or_default().insert(c.id.clone(),row.clone());touched.insert(key);}
            self.inputs[c.source].insert(c.id,row);
        }
        Ok(())
    }
    fn compute_bucket(&self,key:&Row)->Result<Relation,RelError>{
        let mut rows=Vec::new();
        match &self.spec{
            ViewSpec::Join{..}|ViewSpec::MultiJoin{..}=>{
                let buckets:Option<Vec<_>>=self.buckets.iter().map(|b|b.get(key)).collect();
                if let Some(buckets)=buckets{
                    let count=buckets.iter().fold(1usize,|n,b|n.saturating_mul(b.len()));
                    if count>self.max_rows{return Err(RelError::Budget)}
                    rows.push(Vec::new());
                    for b in buckets{let mut next=Vec::new();for prefix in rows{for suffix in b.values(){let mut row=prefix.clone();row.extend(suffix.iter().cloned());next.push(row);}}rows=next;}
                }
            }
            ViewSpec::Aggregate{group,ops}=>{
                if let Some(state)=self.aggregates.get(key){let mut row=key.clone();row.extend(state.values(ops)?);rows.push(row);}
                else if group.is_empty(){rows.push(GroupState::new(ops).values(ops)?);}
            }
            ViewSpec::TopK{..}=>{}
        }
        Ok(rows)
    }
    fn refresh_bucket(&mut self,key:&Row)->Result<(),RelError>{
        let rows=self.compute_bucket(key)?;
        if rows.is_empty(){self.output.remove(key);}else{self.output.insert(key.clone(),rows);}
        Ok(())
    }
    fn check_budget(&mut self)->Result<(),RelError>{
        let input_rows=self.inputs.iter().map(BTreeMap::len).sum::<usize>();
        let output_rows=match &self.spec{ViewSpec::TopK{k,..}=>input_rows.min(*k),_=>self.output.values().map(Vec::len).sum()};
        if input_rows>self.max_rows||output_rows>self.max_rows{return Err(RelError::Budget)}
        let bytes=self.inputs.iter().flat_map(|m|m.iter()).fold(0usize,|n,(id,r)|n.saturating_add(id.len()).saturating_add(row_bytes(r).saturating_mul(2)));
        self.input_bytes=bytes;
        self.output_bytes=self.output.values().flatten().fold(0usize,|n,r|n.saturating_add(row_bytes(r)));
        if self.input_bytes.saturating_add(self.output_bytes)>self.max_bytes{return Err(RelError::Budget)}
        self.stats.input_rows=input_rows;self.stats.output_rows=output_rows;Ok(())
    }
    pub fn apply(&mut self,changes:impl IntoIterator<Item=InputChange>)->Result<(),RelError>{
        // Coalesce repeated mutations and validate all keys before touching
        // the indexes. The undo journal contains only changed input rows.
        let mut final_rows=BTreeMap::new();
        for c in changes{
            if c.source>=self.inputs.len(){return Err(RelError::InvalidColumn)}
            if let Some(row)=&c.after{self.key(c.source,row)?;if let ViewSpec::Aggregate{ops,..}=&self.spec{GroupState::validate(ops,row)?;}}
            final_rows.insert((c.source,c.id),c.after);
        }
        let mut undo=Vec::with_capacity(final_rows.len());let mut touched=BTreeSet::new();
        let mut input_bytes=self.input_bytes;
        for ((source,id),after) in final_rows{
            let before=self.inputs[source].get(&id).cloned();
            if before==after{continue}
            if let Some(row)=&before{input_bytes=input_bytes.saturating_sub(input_cost(&id,row));}
            if let Some(row)=&after{input_bytes=input_bytes.saturating_add(input_cost(&id,row));}
            undo.push(InputChange{source,id:id.clone(),after:before});
            self.change(InputChange{source,id,after},&mut touched).expect("validated input keys");
        }
        // Output stays untouched until every affected bucket has been
        // computed and the projected resource totals have been checked.
        let result=(||{
            let input_rows=self.inputs.iter().map(BTreeMap::len).sum::<usize>();
            if input_rows>self.max_rows||input_bytes>self.max_bytes{return Err(RelError::Budget)}
            let mut output_rows=self.stats.output_rows;let mut output_bytes=self.output_bytes;
            let mut replacements=Vec::with_capacity(touched.len());
            for key in &touched{
                if let Some(old)=self.output.get(key){output_rows-=old.len();output_bytes=output_bytes.saturating_sub(relation_bytes(old));}
                let rows=self.compute_bucket(key)?;
                output_rows=output_rows.saturating_add(rows.len());output_bytes=output_bytes.saturating_add(relation_bytes(&rows));
                replacements.push((key.clone(),rows));
            }
            if let ViewSpec::TopK{k,..}=&self.spec{output_rows=input_rows.min(*k);}
            if output_rows>self.max_rows||input_bytes.saturating_add(output_bytes)>self.max_bytes{return Err(RelError::Budget)}
            Ok((replacements,input_rows,output_rows,output_bytes))
        })();
        match result{
            Ok((replacements,input_rows,output_rows,output_bytes))=>{
                for (key,rows) in replacements{if rows.is_empty(){self.output.remove(&key);}else{self.output.insert(key,rows);}}
                self.input_bytes=input_bytes;self.output_bytes=output_bytes;
                self.stats=ViewStats{input_rows,output_rows,touched_buckets:touched.len()};Ok(())
            }
            Err(error)=>{
                for change in undo.into_iter().rev(){self.change(change,&mut BTreeSet::new()).expect("valid undo");}
                Err(error)
            }
        }
    }
    pub fn rows(&self)->Relation{
        if let ViewSpec::TopK{descending,k,..}=&self.spec{
            let iter:Box<dyn Iterator<Item=&(Row,Id)>>=if *descending{Box::new(self.ordered.iter().rev())}else{Box::new(self.ordered.iter())};
            iter.take(*k).map(|(_,id)|self.inputs[0][id].clone()).collect()
        }else{self.output.values().flatten().cloned().collect()}
    }
}
fn input_cost(id:&Id,row:&Row)->usize{id.len().saturating_add(row_bytes(row).saturating_mul(2))}
fn relation_bytes(rows:&Relation)->usize{rows.iter().fold(0usize,|n,r|n.saturating_add(row_bytes(r)))}
fn row_bytes(row:&Row)->usize{row.iter().fold(std::mem::size_of::<Row>(),|n,v|n.saturating_add(v.memory_bytes()))}
#[cfg(test)]
mod tests{
    use super::*;
    fn change(source:usize,id:u8,values:&[i64])->InputChange{InputChange{source,id:vec![id],after:Some(values.iter().copied().map(Scalar::I64).collect())}}
    #[test]
    fn incremental_join_group_topk(){
        let mut j=IncrementalView::new(ViewSpec::Join{left_column:0,right_column:0},100,100000).unwrap();
        j.apply([change(0,1,&[1,2]),change(0,2,&[2,3]),change(1,1,&[1,7]),change(1,2,&[2,8])]).unwrap();
        assert_eq!(j.rows().len(),2);
        j.apply([change(1,1,&[1,9])]).unwrap();assert_eq!(j.stats().touched_buckets,1);
        assert_eq!(j.rows()[0],vec![Scalar::I64(1),Scalar::I64(2),Scalar::I64(1),Scalar::I64(9)]);
        let mut a=IncrementalView::new(ViewSpec::Aggregate{group:vec![0],ops:vec![Aggregate::Count,Aggregate::SumI64(1)]},100,100000).unwrap();
        a.apply([change(0,1,&[1,2]),change(0,2,&[1,3]),change(0,3,&[2,9])]).unwrap();
        a.apply([InputChange{source:0,id:vec![1],after:None}]).unwrap();assert_eq!(a.stats().touched_buckets,1);
        assert_eq!(a.rows()[0],vec![Scalar::I64(1),Scalar::U64(1),Scalar::I64(3)]);
        let mut k=IncrementalView::new(ViewSpec::TopK{columns:vec![0],descending:true,k:2},100,100000).unwrap();
        k.apply([change(0,1,&[1]),change(0,2,&[2]),change(0,3,&[3])]).unwrap();assert_eq!(k.rows(),vec![vec![Scalar::I64(3)],vec![Scalar::I64(2)]]);
        k.apply([InputChange{source:0,id:vec![3],after:None}]).unwrap();assert_eq!(k.rows(),vec![vec![Scalar::I64(2)],vec![Scalar::I64(1)]]);
    }
}

#[cfg(test)]
mod rollback_tests{
    use super::*;
    fn row(id:u8,value:i64)->InputChange{InputChange{source:0,id:vec![id],after:Some(vec![Scalar::I64(value)])}}
    #[test]
    fn budget_and_overflow_roll_back_only_touched_inputs(){
        let mut view=IncrementalView::new(ViewSpec::Aggregate{group:vec![],ops:vec![Aggregate::SumI64(0)]},3,10000).unwrap();
        view.apply([row(1,i64::MAX)]).unwrap();let old=view.rows();let stats=view.stats();
        assert_eq!(view.apply([row(2,1)]),Err(RelError::Overflow));assert_eq!(view.rows(),old);assert_eq!(view.stats(),stats);
        view.apply([row(1,1),row(2,2)]).unwrap();assert_eq!(view.rows(),vec![vec![Scalar::I64(3)]]);
        assert_eq!(view.apply([row(3,3),row(4,4)]),Err(RelError::Budget));assert_eq!(view.rows(),vec![vec![Scalar::I64(3)]]);
        view.apply([row(3,3)]).unwrap();assert_eq!(view.rows(),vec![vec![Scalar::I64(6)]]);
    }
}

impl ViewSpec{pub fn sources(&self)->usize{match self{Self::Join{..}=>2,Self::MultiJoin{columns}=>if columns.len()>=2{columns.len()}else{0},_=>1}}}
#[derive(Clone)]
struct GroupState{count:u64,sums:Vec<i128>,values:Vec<BTreeMap<Scalar,u64>>}
impl GroupState{
    fn new(ops:&[Aggregate])->Self{Self{count:0,sums:vec![0;ops.len()],values:vec![BTreeMap::new();ops.len()]}}
    fn validate(ops:&[Aggregate],row:&Row)->Result<(),RelError>{
        for op in ops{match *op{Aggregate::Count=>{},Aggregate::SumI64(i)=>if !matches!(row.get(i),Some(Scalar::I64(_)|Scalar::Null)){return Err(RelError::InvalidColumn)},Aggregate::Min(i)|Aggregate::Max(i)=>if row.get(i).is_none(){return Err(RelError::InvalidColumn)}}}Ok(())
    }
    fn update(&mut self,ops:&[Aggregate],row:&Row,add:bool){
        if add{self.count+=1}else{self.count-=1}
        for (n,op) in ops.iter().enumerate(){match *op{
            Aggregate::Count=>{},
            Aggregate::SumI64(i)=>if let Scalar::I64(v)=row[i]{if add{self.sums[n]+=i128::from(v)}else{self.sums[n]-=i128::from(v)}},
            Aggregate::Min(i)|Aggregate::Max(i)=>if add{*self.values[n].entry(row[i].clone()).or_default()+=1;}else{let count=self.values[n].get_mut(&row[i]).expect("retained value");*count-=1;if *count==0{self.values[n].remove(&row[i]);}},
        }}
    }
    fn values(&self,ops:&[Aggregate])->Result<Row,RelError>{
        ops.iter().enumerate().map(|(n,op)|Ok(match op{Aggregate::Count=>Scalar::U64(self.count),Aggregate::SumI64(_)=>Scalar::I64(i64::try_from(self.sums[n]).map_err(|_|RelError::Overflow)?),Aggregate::Min(_)=>self.values[n].first_key_value().map_or(Scalar::Null,|(v,_)|v.clone()),Aggregate::Max(_)=>self.values[n].last_key_value().map_or(Scalar::Null,|(v,_)|v.clone())})).collect()
    }
}
#[cfg(test)]
mod multi_tests{
    use super::*;
    #[test]fn three_way_join_and_incremental_min(){
        let mut v=IncrementalView::new(ViewSpec::MultiJoin{columns:vec![0,0,0]},100,100000).unwrap();
        for source in 0..3{v.apply([InputChange{source,id:vec![1],after:Some(vec![Scalar::I64(1),Scalar::U64(source as u64)])}]).unwrap();}
        assert_eq!(v.rows().len(),1);v.apply([InputChange{source:1,id:vec![1],after:None}]).unwrap();assert!(v.rows().is_empty());
        let mut a=IncrementalView::new(ViewSpec::Aggregate{group:vec![],ops:vec![Aggregate::Min(0),Aggregate::Max(0)]},100,100000).unwrap();
        a.apply([InputChange{source:0,id:vec![1],after:Some(vec![Scalar::I64(1)])},InputChange{source:0,id:vec![2],after:Some(vec![Scalar::I64(2)])}]).unwrap();
        a.apply([InputChange{source:0,id:vec![1],after:None}]).unwrap();assert_eq!(a.rows(),vec![vec![Scalar::I64(2),Scalar::I64(2)]]);
    }
}
