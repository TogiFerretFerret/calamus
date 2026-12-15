//! Index-only projections using existing ordered tuple keys, without record decoding.
use crate::{ManagedCollection,ManagedError,ProjectedRow,Transaction,row_bytes,catalog::PersistentCatalog,codec::Codec,expr::Predicate,plan::{IndexAccess,TypedPlan},schema::{Record,Scalar}};
use std::collections::{BTreeMap,BTreeSet};
struct Covered(BTreeMap<String,Scalar>);
impl Record for Covered{const NAME:&'static str="Covered";fn field(&self,name:&str)->Option<Scalar>{self.0.get(name).cloned()}}
fn fields_used(p:&Predicate,fields:&mut BTreeSet<String>){match p{Predicate::Compare{field,..}=>{fields.insert(field.clone());},Predicate::And(a,b)|Predicate::Or(a,b)=>{fields_used(a,fields);fields_used(b,fields);},Predicate::Not(a)=>fields_used(a,fields),Predicate::True=>{}}}
impl<R:Record,C:Codec<R>> ManagedCollection<R,C>{
    pub(crate) fn covering_project(&self,tx:&Transaction,plan:&TypedPlan)->Result<Option<Vec<ProjectedRow>>,ManagedError<C::Error>>{
        let IndexAccess::Range{index,lower,upper}=&plan.access else{return Ok(None)};
        let index=self.descriptor.schema.indexes.iter().find(|i|&i.name==index).ok_or(ManagedError::Schema)?;
        let fields:Vec<_>=if plan.spec.projection.is_empty(){self.descriptor.schema.fields.iter().map(|f|f.name.clone()).collect()}else{plan.spec.projection.clone()};
        let mut needed:BTreeSet<_>=fields.iter().cloned().collect();
        needed.extend(plan.spec.order.iter().map(|o|o.field.clone()));fields_used(&plan.spec.predicate,&mut needed);
        if !needed.iter().all(|f|index.fields.contains(f)){return Ok(None)}
        PersistentCatalog::require(tx,&self.descriptor)?;
        if plan.spec.limit==Some(0)||upper.as_ref().is_some_and(|u|u<=lower){return Ok(Some(Vec::new()))}
        let prefix=self.descriptor.index_prefix(&index.name);
        let mut rows=Vec::new();let mut bytes=0usize;
        for (key,id) in tx.range_budgeted(Some(lower),upper.as_deref(),plan.spec.max_rows,plan.spec.max_bytes)?{
            let mut tuple=key.strip_prefix(prefix.as_slice()).ok_or(ManagedError::Corrupt)?;
            let mut values=BTreeMap::new();
            for name in &index.fields{values.insert(name.clone(),Scalar::decode_prefix(&mut tuple).ok_or(ManagedError::Corrupt)?);}
            if !index.unique{let mut encoded=Vec::new();crate::key::push_bytes(&mut encoded,&id);if tuple!=encoded{return Err(ManagedError::Corrupt)}}else if !tuple.is_empty(){return Err(ManagedError::Corrupt)}
            let row=Covered(values);
            if !plan.spec.predicate.matches(&row){continue}
            bytes=bytes.saturating_add(id.len()).saturating_add(row.0.values().map(Scalar::memory_bytes).sum::<usize>());
            if bytes>plan.spec.max_bytes{return Err(ManagedError::Limit)}
            rows.push((id,row));
        }
        rows.sort_by(|(a,x),(b,y)|{for o in &plan.spec.order{let cmp=x.0[&o.field].cmp(&y.0[&o.field]);let cmp=if o.descending{cmp.reverse()}else{cmp};if !cmp.is_eq(){return cmp}}a.cmp(b)});
        let mut seen=BTreeSet::new();let mut out=Vec::new();let mut bytes=0usize;
        for (_,r) in rows{
            let row:ProjectedRow=fields.iter().map(|f|r.0[f].clone()).collect();
            if !plan.spec.distinct||seen.insert(row.clone()){
                bytes=bytes.saturating_add(row_bytes(&row).saturating_mul(if plan.spec.distinct{2}else{1}));
                if bytes>plan.spec.max_bytes{return Err(ManagedError::Limit)}out.push(row);
            }
            if plan.spec.limit.is_some_and(|n|out.len()>=n){break}
        }
        Ok(Some(out))
    }
}
