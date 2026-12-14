//! Incremental relational maintenance keyed by stable primary IDs.
//! Only affected join buckets and aggregate groups are recomputed. Top-k
//! uses an ordered key set. Batch application is atomic on error.
use calamus_schema::Scalar;
use calamus_exec::{Aggregate,RelError,Relation,aggregate};
use std::collections::{BTreeMap,BTreeSet};
type Id=Vec<u8>;
type Row=Vec<Scalar>;
type Bucket=BTreeMap<Id,Row>;
type Buckets=BTreeMap<Row,Bucket>;

#[derive(Clone,Debug)]
pub enum ViewSpec{
    Join{left_column:usize,right_column:usize},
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
    inputs:[BTreeMap<Id,Row>;2],
    buckets:[Buckets;2],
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
        let mut this=Self{spec,inputs:Default::default(),buckets:Default::default(),output:Default::default(),ordered:Default::default(),max_rows,max_bytes,stats:ViewStats::default(),input_bytes:0,output_bytes:0};
        if matches!(&this.spec,ViewSpec::Aggregate{group,..} if group.is_empty()){this.refresh_bucket(&Vec::new())?;}
        this.check_budget()?;
        Ok(this)
    }
    pub fn stats(&self)->ViewStats{self.stats}
    fn key(&self,source:usize,row:&Row)->Result<Row,RelError>{
        let columns=match &self.spec{
            ViewSpec::Join{left_column,right_column}=>return row.get(if source==0{*left_column}else{*right_column}).cloned().map(|v|vec![v]).ok_or(RelError::InvalidColumn),
            ViewSpec::Aggregate{group,..}=>group,
            ViewSpec::TopK{columns,..}=>columns,
        };
        columns.iter().map(|&i|row.get(i).cloned().ok_or(RelError::InvalidColumn)).collect()
    }
    fn change(&mut self,c:InputChange,touched:&mut BTreeSet<Row>)->Result<(),RelError>{
        if c.source>1||(c.source==1&&!matches!(self.spec,ViewSpec::Join{..})){return Err(RelError::InvalidColumn)}
        if let Some(old)=self.inputs[c.source].remove(&c.id){
            let key=self.key(c.source,&old)?;
            if matches!(self.spec,ViewSpec::TopK{..}){self.ordered.remove(&(key,c.id.clone()));}
            else{
                let bucket=self.buckets[c.source].get_mut(&key).expect("indexed input");bucket.remove(&c.id);
                if bucket.is_empty(){self.buckets[c.source].remove(&key);}
                touched.insert(key);
            }
        }
        if let Some(row)=c.after{
            let key=self.key(c.source,&row)?;
            if matches!(self.spec,ViewSpec::TopK{..}){self.ordered.insert((key,c.id.clone()));}
            else{self.buckets[c.source].entry(key.clone()).or_default().insert(c.id.clone(),row.clone());touched.insert(key);}
            self.inputs[c.source].insert(c.id,row);
        }
        Ok(())
    }
    fn compute_bucket(&self,key:&Row)->Result<Relation,RelError>{
        let mut rows=Vec::new();
        match &self.spec{
            ViewSpec::Join{..}=>{
                if let (Some(a),Some(b))=(self.buckets[0].get(key),self.buckets[1].get(key)){
                    if a.len().saturating_mul(b.len())>self.max_rows{return Err(RelError::Budget)}
                    for left in a.values(){for right in b.values(){let mut row=left.clone();row.extend(right.iter().cloned());rows.push(row);}}
                }
            }
            ViewSpec::Aggregate{group,ops}=>{
                let input:Relation=self.buckets[0].get(key).map(|b|b.values().cloned().collect()).unwrap_or_default();
                if group.is_empty()||!input.is_empty(){rows=aggregate(&input,group,ops,self.max_rows)?;}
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
            if c.source>1||(c.source==1&&!matches!(self.spec,ViewSpec::Join{..})){return Err(RelError::InvalidColumn)}
            if let Some(row)=&c.after{self.key(c.source,row)?;}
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
