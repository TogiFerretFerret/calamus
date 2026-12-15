//! Independent reference adapter for the actual pinned LMSpec bindings.
//! No dependency on Talon or provider implementations.
use calamus::proto::reflection::{DescriptorProvider,DynamicRecord};
use prost_reflect::{DescriptorPool,MessageDescriptor};
use std::sync::OnceLock;
static POOL:OnceLock<DescriptorPool>=OnceLock::new();
fn descriptor(name:&str)->MessageDescriptor{
    POOL.get_or_init(||DescriptorPool::decode(lmspec::FILE_DESCRIPTOR_SET).expect("valid LMSpec descriptor set")).get_message_by_name(name).expect("known LMSpec message")
}
macro_rules! resource{
    ($name:ident,$full:literal)=>{pub struct $name;impl DescriptorProvider for $name{const NAME:&'static str=$full;fn descriptor()->MessageDescriptor{descriptor($full)}}};
}
resource!(AssignmentSchema,"lmspec.classroom.v1.Assignment");
resource!(CourseSchema,"lmspec.academic.v1.Course");
pub type AssignmentRecord=DynamicRecord<AssignmentSchema>;
pub type CourseRecord=DynamicRecord<CourseSchema>;
/// Canonical opaque provider-scoped resource identity. Kind is included,
/// so resources from different providers/instances/kinds cannot collide.
pub fn resource_key(reference:&lmspec::common::v1::ResourceRef)->Vec<u8>{
    let mut key=Vec::new();calamus::key::push_str(&mut key,&reference.provider_id);calamus::key::push_str(&mut key,&reference.instance_id);calamus::key::push_i64(&mut key,i64::from(reference.kind));calamus::key::push_str(&mut key,&reference.resource_id);key
}
#[cfg(test)]
mod tests{
    use super::*;
    use calamus::{Database,ManagedCollection,SyncStore,TypedSubscription,TypedEvent,plan::TypedQuery,expr::{TypedExpr,Predicate,Compare},schema::{Index,Scalar,Record},proto::reflection::ReflectionCodec};
    use lmspec::classroom::v1::Assignment;
    #[test]
    fn actual_generated_messages_and_reactive_sync_replay(){
        let db=Database::default();let sync=SyncStore::new("synthetic","school","assignments");
        let mut tx=db.begin().unwrap();
        let c=ManagedCollection::<AssignmentRecord,_>::create(&mut tx,"assignments",AssignmentSchema::NAME,ReflectionCodec,vec![Index{name:"title".into(),fields:vec!["title".into()],unique:false}]).unwrap();tx.commit().unwrap();
        let q=TypedQuery::new().filter(TypedExpr::new(Predicate::Compare{field:"title".into(),op:Compare::Eq,value:Scalar::String("Mathematics".into())}));
        let mut sub=TypedSubscription::subscribe(db.clone(),c,q).unwrap();
        assert!(matches!(sub.recv().unwrap(),TypedEvent::Snapshot{..}));
        sync.import(&db,None,b"1",|tx|{
            let c=ManagedCollection::<AssignmentRecord,_>::open(tx,"assignments",AssignmentSchema::NAME,ReflectionCodec)?;
            let row=AssignmentRecord::from_message(&Assignment{title:"Mathematics".into(),..Default::default()}).unwrap();
            assert_eq!(row.field("title"),Some(Scalar::String("Mathematics".into())));
            c.put(tx,b"synthetic-id",&row)?;Ok::<(),calamus::ManagedError<prost::DecodeError>>(())
        }).unwrap();
        assert!(matches!(sub.recv().unwrap(),TypedEvent::Replacement{..}));
        let tx=db.begin().unwrap();assert_eq!(sync.checkpoint(&tx).unwrap(),Some(b"1".to_vec()));
    }
}
