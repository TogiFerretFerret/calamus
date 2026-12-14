use calamus_catalog::Descriptor;
use calamus_expr::{Compare,Predicate,TypedExpr};
use calamus_schema::{FieldRef,FieldValue,Record,Scalar};
use std::marker::PhantomData;
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct Order{pub field:String,pub descending:bool}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct QuerySpec{pub predicate:Predicate,pub order:Vec<Order>,pub projection:Vec<String>,pub distinct:bool,pub limit:Option<usize>,pub max_rows:usize,pub max_bytes:usize}
pub struct TypedQuery<R:Record>{spec:QuerySpec,marker:PhantomData<fn()->R>}
impl<R:Record> Default for TypedQuery<R>{fn default()->Self{Self::new()}}
impl<R:Record> TypedQuery<R>{
    pub fn new()->Self{Self{spec:QuerySpec{predicate:Predicate::True,order:Vec::new(),projection:Vec::new(),distinct:false,limit:None,max_rows:100_000,max_bytes:64*1024*1024},marker:PhantomData}}
    pub fn filter(mut self,expr:TypedExpr<R>)->Self{self.spec.predicate=expr.into_predicate();self}
    pub fn order_by<T:FieldValue>(mut self,f:FieldRef<R,T>,descending:bool)->Self{self.spec.order.push(Order{field:f.name().into(),descending});self}
    pub fn select<T:FieldValue>(mut self,f:FieldRef<R,T>)->Self{self.spec.projection.push(f.name().into());self}
    pub fn distinct(mut self)->Self{self.spec.distinct=true;self}
    pub fn limit(mut self,n:usize)->Self{self.spec.limit=Some(n);self}
    pub fn max_rows(mut self,n:usize)->Self{self.spec.max_rows=n;self}
    pub fn max_bytes(mut self,n:usize)->Self{self.spec.max_bytes=n;self}
    pub fn spec(&self)->&QuerySpec{&self.spec}
}
#[derive(Clone,Debug,Eq,PartialEq)]
pub enum IndexAccess{Scan,Range{index:String,lower:Vec<u8>,upper:Option<Vec<u8>>},Intersection(Vec<IndexAccess>)}
#[derive(Clone,Debug,Eq,PartialEq)]
pub struct TypedPlan{pub spec:QuerySpec,pub access:IndexAccess,pub ordered:bool}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum PlanError{InvalidField,InvalidBudget}
fn conjunction<'a>(p:&'a Predicate,out:&mut Vec<(&'a str,Compare,&'a Scalar)>){
    match p{Predicate::Compare{field,op,value}=>out.push((field,*op,value)),Predicate::And(a,b)=>{conjunction(a,out);conjunction(b,out)},_=>{}}
}
pub fn plan_typed(d:&Descriptor,spec:&QuerySpec)->Result<TypedPlan,PlanError>{
    if spec.max_rows==0||spec.max_bytes==0{return Err(PlanError::InvalidBudget)}
    let exists=|name:&str|d.schema.fields.iter().any(|f|f.name==name);
    if !spec.predicate.validate(&d.schema)||spec.order.iter().any(|o|!exists(&o.field))||spec.projection.iter().any(|f|!exists(f)){return Err(PlanError::InvalidField)}
    let mut comparisons=Vec::new();conjunction(&spec.predicate,&mut comparisons);
    let mut best=(0usize,IndexAccess::Scan,false);
    let mut selective=Vec::new();
    for index in &d.schema.indexes{
        let mut prefix=d.index_prefix(&index.name);let mut equal=0;
        for field in &index.fields{
            if let Some((_,_,v))=comparisons.iter().find(|(f,op,_)|*f==field&&*op==Compare::Eq){v.encode(&mut prefix);equal+=1;}else{break;}
        }
        let mut lower=prefix.clone();let mut upper=calamus_key::prefix_end(&prefix);let mut range=false;
        if let Some(field)=index.fields.get(equal){
            for (_,op,value) in comparisons.iter().filter(|(f,_,_)|*f==field){
                let mut bound=prefix.clone();value.encode(&mut bound);
                match op{
                    Compare::Ge=>{lower=lower.max(bound);range=true;}
                    Compare::Gt=>{if let Some(b)=calamus_key::prefix_end(&bound){lower=lower.max(b);range=true;}}
                    Compare::Lt=>{upper=Some(upper.map_or(bound.clone(),|u|u.min(bound)));range=true;}
                    Compare::Le=>{if let Some(b)=calamus_key::prefix_end(&bound){upper=Some(upper.map_or(b.clone(),|u|u.min(b)));range=true;}}
                    _=>{}
                }
            }
        }
        let ordered=!spec.order.is_empty()&&spec.order.iter().enumerate().all(|(i,o)|!o.descending&&index.fields.get(equal+i)==Some(&o.field));
        let score=equal*4+usize::from(range)*2+usize::from(ordered);
        let access=IndexAccess::Range{index:index.name.clone(),lower,upper};
        if score>=2{selective.push(access.clone());}
        if score>best.0{best=(score,access,ordered);}
    }
    if selective.len()>1 && spec.order.is_empty(){best.1=IndexAccess::Intersection(selective);best.2=false;}
    Ok(TypedPlan{spec:spec.clone(),access:best.1,ordered:best.2})
}
