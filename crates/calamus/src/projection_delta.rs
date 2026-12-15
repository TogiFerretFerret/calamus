//! Ordered projection deltas, preserving duplicates and positional ordering.
use crate::{Generation,ProjectedRow,TypedEvent};
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum ProjectionEvent{Reset{generation:Generation,rows:Vec<ProjectedRow>},Splice{from:Generation,to:Generation,offset:usize,removed:usize,inserted:Vec<ProjectedRow>}}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum ProjectionError{Generation,InvalidSplice}
#[derive(Default)]
pub struct ProjectionCursor{generation:Option<Generation>,rows:Vec<ProjectedRow>}
impl ProjectionCursor{
    pub fn rows(&self)->&[ProjectedRow]{&self.rows}
    pub fn encode(&mut self,event:TypedEvent)->Result<ProjectionEvent,ProjectionError>{
        match event{
            TypedEvent::Snapshot{generation,rows}|TypedEvent::ResetRequired{generation,rows}=>{self.generation=Some(generation);self.rows=rows.clone();Ok(ProjectionEvent::Reset{generation,rows})}
            TypedEvent::Replacement{from,to,rows}=>{
                if self.generation!=Some(from)||to<=from{return Err(ProjectionError::Generation)}
                let prefix=self.rows.iter().zip(&rows).take_while(|(a,b)|a==b).count();
                let suffix=self.rows[prefix..].iter().rev().zip(rows[prefix..].iter().rev()).take_while(|(a,b)|a==b).count();
                let removed=self.rows.len()-prefix-suffix;let inserted=rows[prefix..rows.len()-suffix].to_vec();
                self.rows=rows;self.generation=Some(to);Ok(ProjectionEvent::Splice{from,to,offset:prefix,removed,inserted})
            }
        }
    }
    pub fn apply(&mut self,event:ProjectionEvent)->Result<(),ProjectionError>{
        match event{
            ProjectionEvent::Reset{generation,rows}=>{self.rows=rows;self.generation=Some(generation);}
            ProjectionEvent::Splice{from,to,offset,removed,inserted}=>{
                if self.generation!=Some(from)||to<=from{return Err(ProjectionError::Generation)}
                let end=offset.checked_add(removed).filter(|&n|n<=self.rows.len()).ok_or(ProjectionError::InvalidSplice)?;
                self.rows.splice(offset..end,inserted);self.generation=Some(to);
            }
        }Ok(())
    }
}

#[cfg(test)]
mod tests{
    use super::*;use crate::schema::Scalar;
    #[test]fn splice_roundtrip_with_duplicates(){
        let rows=|a:&[i64]|a.iter().map(|v|vec![Scalar::I64(*v)]).collect();
        let mut producer=ProjectionCursor::default();let mut consumer=ProjectionCursor::default();
        consumer.apply(producer.encode(TypedEvent::Snapshot{generation:Generation(1),rows:rows(&[1,2,2,3])}).unwrap()).unwrap();
        consumer.apply(producer.encode(TypedEvent::Replacement{from:Generation(1),to:Generation(2),rows:rows(&[1,2,4,3])}).unwrap()).unwrap();
        assert_eq!(consumer.rows(),producer.rows());
    }
}
