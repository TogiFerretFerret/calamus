//! Typed query execution with full transaction predicate tracking.
use crate::{ManagedCollection,ManagedError,RecordRows,Transaction,catalog::PersistentCatalog,codec::Codec,schema::{Record,Scalar},plan::{TypedQuery,TypedPlan,IndexAccess,plan_typed}};
use std::collections::BTreeSet;
pub type ProjectedRow=Vec<Scalar>;
impl<R:Record,C:Codec<R>> ManagedCollection<R,C>{
    pub fn explain(&self,q:&TypedQuery<R>)->Result<TypedPlan,ManagedError<C::Error>>{plan_typed(&self.descriptor,q.spec()).map_err(|_|ManagedError::Schema)}
    pub fn query(&self,tx:&Transaction,q:&TypedQuery<R>)->Result<RecordRows<R>,ManagedError<C::Error>>{
        let plan=self.explain(q)?;
        if plan.spec.distinct||!plan.spec.projection.is_empty(){return Err(ManagedError::Schema)}
        self.execute_typed(tx,&plan,true)
    }
    pub fn project(&self,tx:&Transaction,q:&TypedQuery<R>)->Result<Vec<ProjectedRow>,ManagedError<C::Error>>{
        let plan=self.explain(q)?;
        if let Some(rows)=self.covering_project(tx,&plan)?{return Ok(rows)}
        if plan.spec.order.is_empty() && !plan.spec.distinct && matches!(plan.access,IndexAccess::Scan){
            let mut out=Vec::new();let mut bytes=0usize;
            self.stream_project(tx,q,|row|{bytes=bytes.saturating_add(row_bytes(&row));if bytes>plan.spec.max_bytes{return Err(ManagedError::Limit)}out.push(row);Ok(true)})?;
            return Ok(out)
        }
        let rows=self.execute_typed(tx,&plan,false)?;
        let fields:Vec<_>=if plan.spec.projection.is_empty(){self.descriptor.schema.fields.iter().map(|f|f.name.as_str()).collect()}else{plan.spec.projection.iter().map(String::as_str).collect()};
        let mut seen=BTreeSet::new();let mut out=Vec::new();let mut bytes=0usize;
        for (_,r) in rows{
            let row=fields.iter().map(|f|r.field(f).ok_or(ManagedError::Schema)).collect::<Result<Vec<_>,_>>()?;
            if !plan.spec.distinct||seen.insert(row.clone()){bytes=bytes.saturating_add(row_bytes(&row).saturating_mul(if plan.spec.distinct{2}else{1}));if bytes>plan.spec.max_bytes{return Err(ManagedError::Limit)}out.push(row);}
            if plan.spec.limit.is_some_and(|n|out.len()>=n){break;}
        }
        Ok(out)
    }
    fn execute_typed(&self,tx:&Transaction,plan:&TypedPlan,limit:bool)->Result<RecordRows<R>,ManagedError<C::Error>>{
        PersistentCatalog::require(tx,&self.descriptor)?;
        if plan.spec.limit==Some(0){return Ok(Vec::new())}
        let mut rows=Vec::new();let mut bytes=0usize;
        match &plan.access{
            IndexAccess::Scan=>{
                let prefix=self.descriptor.record_prefix();
                for (k,v) in tx.range_budgeted(Some(&prefix),crate::key::prefix_end(&prefix).as_deref(),plan.spec.max_rows,plan.spec.max_bytes)?{
                    let r=self.decode(&v)?;
                    if plan.spec.predicate.matches(&r){rows.push((k[prefix.len()..].to_vec(),r));}
                }
            }
            access=>{
                for id in index_ids(tx,access,plan.spec.max_rows,plan.spec.max_bytes)?{
                    let raw=tx.get(&self.descriptor.record_key(&id))?.ok_or(ManagedError::Corrupt)?;
                    bytes=bytes.saturating_add(id.len()).saturating_add(raw.len());if bytes>plan.spec.max_bytes{return Err(ManagedError::Limit)}
                    let r=self.decode(&raw)?;
                    if plan.spec.predicate.matches(&r){rows.push((id,r));}
                }
            }
        }
        let cmp=|(a,x): &(Vec<u8>,R),(b,y): &(Vec<u8>,R)|{
            for o in &plan.spec.order{let cmp=x.field(&o.field).cmp(&y.field(&o.field));let cmp=if o.descending{cmp.reverse()}else{cmp};if !cmp.is_eq(){return cmp}}
            a.cmp(b)
        };
        if limit && let Some(n)=plan.spec.limit && n<rows.len(){rows.select_nth_unstable_by(n,cmp);rows.truncate(n);}
        rows.sort_by(cmp);
        Ok(rows)
    }
}

fn index_ids(tx:&Transaction,access:&IndexAccess,budget:usize,bytes:usize)->Result<BTreeSet<Vec<u8>>,crate::TxnError>{
    match access{
        IndexAccess::Range{lower,upper,..}=>{
            if upper.as_ref().is_some_and(|u|u<=lower){return Ok(BTreeSet::new())}
            Ok(tx.range_budgeted(Some(lower),upper.as_deref(),budget,bytes)?.into_iter().map(|(_,id)|id).collect())
        }
        IndexAccess::Intersection(parts)=>{
            let mut sets=parts.iter();let Some(first)=sets.next() else{return Ok(BTreeSet::new())};
            let mut ids=index_ids(tx,first,budget,bytes)?;
            for part in sets{let next=index_ids(tx,part,budget,bytes)?;ids.retain(|id|next.contains(id));}
            Ok(ids)
        }
        IndexAccess::Scan=>Err(crate::TxnError::InvalidRange),
    }
}

impl<R:Record,C:Codec<R>> ManagedCollection<R,C>{
    /// Persistent-index nested-loop equijoin. Left rows contain projected
    /// scalar values. The right index's first field is probed for each left
    /// key, with the full predicate and primary fetch tracked transactionally.
    pub fn index_join(&self,tx:&Transaction,left:&[ProjectedRow],left_column:usize,index_name:&str,
        right_fields:&[String],budget:usize)->Result<Vec<ProjectedRow>,ManagedError<C::Error>>{
        PersistentCatalog::require(tx,&self.descriptor)?;
        if left.len()>budget{return Err(ManagedError::Limit)}
        let index=self.descriptor.schema.indexes.iter().find(|i|i.name==index_name).ok_or(ManagedError::Schema)?;
        let field=self.descriptor.schema.fields.iter().find(|f|f.name==index.fields[0]).ok_or(ManagedError::Schema)?;
        if right_fields.iter().any(|name|!self.descriptor.schema.fields.iter().any(|f|f.name==*name)){return Err(ManagedError::Schema)}
        let mut result=Vec::new();
        for row in left{
            let value=row.get(left_column).ok_or(ManagedError::Schema)?;
            if match value.kind(){None=>!field.nullable,Some(k)=>k!=field.kind}{continue}
            let prefix=self.index_tuple_prefix(index,std::slice::from_ref(value));
            for (_,id) in tx.prefix_bounded(&prefix,budget.saturating_sub(result.len()))?{
                let record=self.get(tx,&id)?.ok_or(ManagedError::Corrupt)?;
                if record.field(&field.name).as_ref()!=Some(value){return Err(ManagedError::Corrupt)}
                let mut joined=row.clone();
                for name in right_fields{joined.push(record.field(name).ok_or(ManagedError::Schema)?);}
                result.push(joined);
            }
        }
        Ok(result)
    }
}

pub fn row_bytes(row:&[Scalar])->usize{row.iter().fold(std::mem::size_of::<ProjectedRow>(),|n,v|n.saturating_add(v.memory_bytes()))}
impl<R:Record,C:Codec<R>> ManagedCollection<R,C>{
    /// Streaming projection in primary-key order. Complex ordering and
    /// distinct are explicitly rejected; callers can use project instead.
    pub fn stream_project(&self,tx:&Transaction,q:&TypedQuery<R>,mut visit:impl FnMut(ProjectedRow)->Result<bool,ManagedError<C::Error>>)->Result<(),ManagedError<C::Error>>{
        let plan=self.explain(q)?;
        if !plan.spec.order.is_empty()||plan.spec.distinct{return Err(ManagedError::Schema)}
        PersistentCatalog::require(tx,&self.descriptor)?;
        if plan.spec.limit==Some(0){return Ok(())}
        let prefix=self.descriptor.record_prefix();
        let fields:Vec<_>=if plan.spec.projection.is_empty(){self.descriptor.schema.fields.iter().map(|f|f.name.as_str()).collect()}else{plan.spec.projection.iter().map(String::as_str).collect()};
        let mut candidates=0usize;let mut emitted=0usize;
        tx.visit_range(Some(&prefix),crate::key::prefix_end(&prefix).as_deref(),|k,v|{
            candidates+=1;if candidates>plan.spec.max_rows||k.len().saturating_add(v.len())>plan.spec.max_bytes{return Err(ManagedError::Limit)}
            let record=self.decode(&v)?;
            if !plan.spec.predicate.matches(&record){return Ok(true)}
            let row=fields.iter().map(|f|record.field(f).ok_or(ManagedError::Schema)).collect::<Result<ProjectedRow,_>>()?;
            if row_bytes(&row)>plan.spec.max_bytes{return Err(ManagedError::Limit)}
            emitted+=1;
            Ok(visit(row)?&&plan.spec.limit.is_none_or(|n|emitted<n))
        })
    }
}
