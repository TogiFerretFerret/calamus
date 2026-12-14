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
        let rows=self.execute_typed(tx,&plan,false)?;
        let fields:Vec<_>=if plan.spec.projection.is_empty(){self.descriptor.schema.fields.iter().map(|f|f.name.as_str()).collect()}else{plan.spec.projection.iter().map(String::as_str).collect()};
        let mut seen=BTreeSet::new();let mut out=Vec::new();
        for (_,r) in rows{
            let row=fields.iter().map(|f|r.field(f).ok_or(ManagedError::Schema)).collect::<Result<Vec<_>,_>>()?;
            if !plan.spec.distinct||seen.insert(row.clone()){out.push(row);}
            if plan.spec.limit.is_some_and(|n|out.len()>=n){break;}
        }
        Ok(out)
    }
    fn execute_typed(&self,tx:&Transaction,plan:&TypedPlan,limit:bool)->Result<RecordRows<R>,ManagedError<C::Error>>{
        PersistentCatalog::require(tx,&self.descriptor)?;
        if plan.spec.limit==Some(0){return Ok(Vec::new())}
        let mut rows=Vec::new();
        match &plan.access{
            IndexAccess::Scan=>{
                let prefix=self.descriptor.record_prefix();
                for (k,v) in tx.prefix_bounded(&prefix,plan.spec.max_rows)?{
                    let r=self.decode(&v)?;
                    if plan.spec.predicate.matches(&r){rows.push((k[prefix.len()..].to_vec(),r));}
                }
            }
            IndexAccess::Range{lower,upper,..}=>{
                if upper.as_ref().is_some_and(|u|u<=lower){return Ok(Vec::new())}
                for (_,id) in tx.range_bounded(Some(lower),upper.as_deref(),plan.spec.max_rows)?{
                    let r=self.get(tx,&id)?.ok_or(ManagedError::Corrupt)?;
                    if plan.spec.predicate.matches(&r){rows.push((id,r));}
                }
            }
        }
        if !plan.spec.order.is_empty(){rows.sort_by(|(a,x),(b,y)|{
            for o in &plan.spec.order{let cmp=x.field(&o.field).cmp(&y.field(&o.field));let cmp=if o.descending{cmp.reverse()}else{cmp};if !cmp.is_eq(){return cmp}}
            a.cmp(b)
        });}else{rows.sort_by(|(a,_),(b,_)|a.cmp(b));}
        if limit{rows.truncate(plan.spec.limit.unwrap_or(usize::MAX));}
        Ok(rows)
    }
}
