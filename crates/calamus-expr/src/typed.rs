//! Schema-aware scalar predicates with two-valued null-first total ordering.
use calamus_schema::{FieldRef,FieldValue,Record,Scalar,Schema};
use std::marker::PhantomData;
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Compare{Eq,Ne,Lt,Le,Gt,Ge}
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum Predicate{True,Compare{field:String,op:Compare,value:Scalar},And(Box<Self>,Box<Self>),Or(Box<Self>,Box<Self>),Not(Box<Self>)}
impl Predicate{
    pub fn matches<R:Record>(&self,row:&R)->bool{
        match self{Self::True=>true,Self::Compare{field,op,value}=>row.field(field).is_some_and(|v|match op{Compare::Eq=>v==*value,Compare::Ne=>v!=*value,Compare::Lt=>v<*value,Compare::Le=>v<=*value,Compare::Gt=>v>*value,Compare::Ge=>v>=*value}),Self::And(a,b)=>a.matches(row)&&b.matches(row),Self::Or(a,b)=>a.matches(row)||b.matches(row),Self::Not(a)=>!a.matches(row)}
    }
    pub fn validate(&self,schema:&Schema)->bool{
        match self{Self::True=>true,Self::Compare{field,value,..}=>schema.fields.iter().any(|f|f.name==*field&&match value.kind(){None=>f.nullable,Some(k)=>k==f.kind}),Self::And(a,b)|Self::Or(a,b)=>a.validate(schema)&&b.validate(schema),Self::Not(a)=>a.validate(schema)}
    }
}
pub struct TypedExpr<R:Record>{predicate:Predicate,marker:PhantomData<fn()->R>}
impl<R:Record> TypedExpr<R>{
    pub fn new(predicate:Predicate)->Self{Self{predicate,marker:PhantomData}}
    pub fn all()->Self{Self::new(Predicate::True)}
    pub fn and(self,other:Self)->Self{Self::new(Predicate::And(Box::new(self.predicate),Box::new(other.predicate)))}
    pub fn or(self,other:Self)->Self{Self::new(Predicate::Or(Box::new(self.predicate),Box::new(other.predicate)))}
    pub fn negate(self)->Self{Self::new(Predicate::Not(Box::new(self.predicate)))}
    pub fn into_predicate(self)->Predicate{self.predicate}
}
pub trait FieldPredicate<R:Record,T:FieldValue>{
    fn compare(self,op:Compare,value:T)->TypedExpr<R>;
    fn eq(self,value:T)->TypedExpr<R> where Self:Sized{self.compare(Compare::Eq,value)}
    fn ne(self,value:T)->TypedExpr<R> where Self:Sized{self.compare(Compare::Ne,value)}
    fn lt(self,value:T)->TypedExpr<R> where Self:Sized{self.compare(Compare::Lt,value)}
    fn le(self,value:T)->TypedExpr<R> where Self:Sized{self.compare(Compare::Le,value)}
    fn gt(self,value:T)->TypedExpr<R> where Self:Sized{self.compare(Compare::Gt,value)}
    fn ge(self,value:T)->TypedExpr<R> where Self:Sized{self.compare(Compare::Ge,value)}
}
impl<R:Record,T:FieldValue> FieldPredicate<R,T> for FieldRef<R,T>{
    fn compare(self,op:Compare,value:T)->TypedExpr<R>{TypedExpr::new(Predicate::Compare{field:self.name().into(),op,value:value.scalar()})}
}
