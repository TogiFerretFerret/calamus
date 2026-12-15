use calamus::{CalamusRecord,Database,ManagedCollection,ManagedError,codec::Codec,schema::{Index,Record,Scalar},catalog::PersistentCatalog};
#[derive(CalamusRecord,Debug,PartialEq)]
struct Item{due:i64,course:String,done:bool}
#[derive(Clone,Copy)]
struct ItemCodec;
impl Codec<Item> for ItemCodec{
    type Error=();
    fn encode(&self,r:&Item)->Result<Vec<u8>,()>{let mut b=r.due.to_le_bytes().to_vec();b.push(u8::from(r.done));b.extend(r.course.as_bytes());Ok(b)}
    fn decode(&self,b:&[u8])->Result<Item,()>{if b.len()<9{return Err(())}Ok(Item{due:i64::from_le_bytes(b[..8].try_into().map_err(|_|())?),done:b[8]!=0,course:String::from_utf8(b[9..].to_vec()).map_err(|_|())?})}
}
fn unique()->Index{Index{name:"course_due".into(),fields:vec!["course".into(),"due".into()],unique:true}}
#[test]
fn persistent_catalog_index_atomicity_and_rebuild(){
    let path=std::env::temp_dir().join(format!("calamus-managed-{}-{}.db",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let item=Item{due:7,course:"math".into(),done:false};
    assert_eq!(Item::field_due().name(),"due");assert_eq!(item.field("due"),Some(Scalar::I64(7)));
    {
        let db=Database::create_file(&path).unwrap();let mut tx=db.begin().unwrap();
        let c=ManagedCollection::create(&mut tx,"items","item-v1",ItemCodec,vec![unique()]).unwrap();
        c.put(&mut tx,b"a",&item).unwrap();
        assert!(matches!(c.put(&mut tx,b"b",&item),Err(ManagedError::Unique(_))));
        assert!(c.get(&tx,b"b").unwrap().is_none());tx.commit().unwrap();
        let mut a=db.begin().unwrap();let mut b=db.begin().unwrap();
        let other=Item{due:8,course:"math".into(),done:false};
        c.put(&mut a,b"b",&other).unwrap();c.put(&mut b,b"c",&other).unwrap();
        a.commit().unwrap();assert!(b.commit().is_err());
    }
    {
        let db=Database::open_file(&path).unwrap();let mut tx=db.begin().unwrap();
        let c=ManagedCollection::open(&tx,"items","item-v1",ItemCodec).unwrap();
        assert_eq!(c.get(&tx,b"a").unwrap(),Some(item));assert_eq!(PersistentCatalog::list(&tx).unwrap().len(),1);
        let stale=ManagedCollection::open(&tx,"items","item-v1",ItemCodec).unwrap();
        let c=c.rebuild_indexes(&mut tx,vec![Index{name:"done".into(),fields:vec!["done".into()],unique:false}]).unwrap();
        assert!(stale.get(&tx,b"a").is_err());assert!(c.delete(&mut tx,b"a").unwrap());tx.commit().unwrap();
        let tx=db.begin().unwrap();assert_eq!(c.scan(&tx).unwrap().len(),1);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn typed_composite_range_projection_and_budget(){
    use calamus::{expr::FieldPredicate,plan::{TypedQuery,IndexAccess},schema::Scalar};
    let db=Database::default();let mut tx=db.begin().unwrap();
    let c=ManagedCollection::create(&mut tx,"items","item-v1",ItemCodec,vec![unique()]).unwrap();
    for n in 0..10i64{c.put(&mut tx,&n.to_be_bytes(),&Item{due:n,course:"math".into(),done:n%2==0}).unwrap();}
    let q=TypedQuery::new().filter(Item::field_course().eq("math".into()).and(Item::field_due().ge(3)).and(Item::field_due().lt(8))).order_by(Item::field_due(),true).limit(2);
    assert!(matches!(c.explain(&q).unwrap().access,IndexAccess::Range{..}));
    assert_eq!(c.query(&tx,&q).unwrap().into_iter().map(|(_,r)|r.due).collect::<Vec<_>>(),vec![7,6]);
    let q=TypedQuery::new().select(Item::field_done()).distinct();
    assert_eq!(c.project(&tx,&q).unwrap(),vec![vec![Scalar::Bool(true)],vec![Scalar::Bool(false)]]);
    assert!(c.query(&tx,&TypedQuery::new().max_rows(2)).is_err());
}

#[test]
fn typed_push_projection_suppresses_irrelevant_fields_and_tracks_delivery(){
    use calamus::{TypedSubscription,TypedEvent,Generation,plan::TypedQuery};
    let db=Database::default();let mut tx=db.begin().unwrap();
    let c=ManagedCollection::create(&mut tx,"items","item-v1",ItemCodec,vec![unique()]).unwrap();
    c.put(&mut tx,b"a",&Item{due:1,course:"math".into(),done:false}).unwrap();tx.commit().unwrap();
    let mut sub=TypedSubscription::subscribe(db.clone(),c,TypedQuery::new().select(Item::field_due())).unwrap();
    assert!(matches!(sub.recv().unwrap(),TypedEvent::Snapshot{generation:Generation(1),..}));
    let mut tx=db.begin().unwrap();let c=ManagedCollection::open(&tx,"items","item-v1",ItemCodec).unwrap();
    c.put(&mut tx,b"a",&Item{due:1,course:"math".into(),done:true}).unwrap();tx.commit().unwrap();
    assert!(sub.try_next().unwrap().is_none());
    let mut tx=db.begin().unwrap();c.put(&mut tx,b"a",&Item{due:2,course:"math".into(),done:true}).unwrap();tx.commit().unwrap();
    assert_eq!(sub.recv().unwrap(),TypedEvent::Replacement{from:Generation(1),to:Generation(3),rows:vec![vec![Scalar::I64(2)]]});
}

#[derive(CalamusRecord,Debug,PartialEq)]
struct NewItem{due:i64,course:String,done:bool,priority:Option<u64>}
#[derive(Clone,Copy)]
struct NewCodec;
impl Codec<NewItem> for NewCodec{
    type Error=();
    fn encode(&self,r:&NewItem)->Result<Vec<u8>,()>{let mut out=r.priority.unwrap_or(u64::MAX).to_le_bytes().to_vec();out.extend(ItemCodec.encode(&Item{due:r.due,course:r.course.clone(),done:r.done})?);Ok(out)}
    fn decode(&self,b:&[u8])->Result<NewItem,()>{if b.len()<8{return Err(())}let p=u64::from_le_bytes(b[..8].try_into().map_err(|_|())?);let r=ItemCodec.decode(&b[8..])?;Ok(NewItem{due:r.due,course:r.course,done:r.done,priority:(p!=u64::MAX).then_some(p)})}
}
#[test]
fn record_migration_and_persistent_index_join(){
    let db=Database::default();let mut tx=db.begin().unwrap();
    let c=ManagedCollection::create(&mut tx,"items","item-v1",ItemCodec,vec![unique()]).unwrap();
    for n in 0..3i64{c.put(&mut tx,&n.to_be_bytes(),&Item{due:n,course:"math".into(),done:false}).unwrap();}
    tx.commit().unwrap();
    let mut tx=db.begin().unwrap();
    let c=c.migrate(&mut tx,"item-v2",NewCodec,vec![unique()],|r|Ok(NewItem{due:r.due,course:r.course,done:r.done,priority:Some(1)})).unwrap();
    assert_eq!(c.descriptor().version,2);
    assert_eq!(c.scan(&tx).unwrap().len(),3);
    let joined=c.index_join(&tx,&[vec![Scalar::String("math".into())]],0,"course_due",&["due".into()],10).unwrap();
    assert_eq!(joined.len(),3);
    assert_eq!(joined[0],vec![Scalar::String("math".into()),Scalar::I64(0)]);
    tx.commit().unwrap();
    let tx=db.begin().unwrap();assert!(ManagedCollection::open(&tx,"items","item-v1",ItemCodec).is_err());
    assert_eq!(c.scan(&tx).unwrap()[0].1.priority,Some(1));
}

#[derive(CalamusRecord)]
struct Nested { due: i16 }
#[derive(CalamusRecord)]
struct Outer { #[calamus(nested)] meta: Nested, #[calamus(skip)] opaque: Vec<String> }
#[test]
fn nested_fields_and_reserved_namespace(){
    use calamus::{expr::FieldPredicate,txn::MANAGED_PREFIX,TxnError};
    let r=Outer{meta:Nested{due:3},opaque:vec!["kept by codec".into()]};
    assert_eq!(r.opaque.len(),1);
    assert_eq!(Outer::fields()[0].name,"meta.due");
    assert_eq!(r.field("meta.due"),Some(Scalar::I64(3)));
    assert!(Outer::field_meta(Nested::field_due()).ge(2).into_predicate().matches(&r));
    let db=Database::default();let mut tx=db.begin().unwrap();
    assert!(matches!(tx.put(MANAGED_PREFIX.to_vec(),vec![1]),Err(TxnError::ReservedNamespace)));
    assert!(matches!(tx.delete(MANAGED_PREFIX),Err(TxnError::ReservedNamespace)));
}

#[derive(CalamusRecord)]
struct OptionalOuter{#[calamus(optional_nested)] meta:Option<Nested>,timestamp:calamus::schema::Timestamp,wide:i128}
#[test]
fn optional_nested_and_extended_scalars(){
    use calamus::expr::FieldPredicate;
    let row=OptionalOuter{meta:None,timestamp:calamus::schema::Timestamp(-1),wide:i128::MIN};
    assert_eq!(row.field("meta.due"),Some(Scalar::Null));
    assert!(OptionalOuter::field_meta(Nested::field_due()).eq(None).into_predicate().matches(&row));
    assert!(OptionalOuter::fields().iter().find(|f|f.name=="meta.due").unwrap().nullable);
    let mut a=Vec::new();let mut b=Vec::new();Scalar::I128(i128::MIN).encode(&mut a);Scalar::I128(0).encode(&mut b);assert!(a<b);
}

#[test]
fn streaming_and_cross_collection_optimizer(){
    use calamus::{plan::TypedQuery,JoinQuery,JoinStrategy,join_collections};
    let db=Database::default();let mut tx=db.begin().unwrap();
    let a=ManagedCollection::create(&mut tx,"a","item-v1",ItemCodec,vec![unique()]).unwrap();
    let b=ManagedCollection::create(&mut tx,"b","item-v1",ItemCodec,vec![unique()]).unwrap();
    for n in 0..3i64{let row=Item{due:n,course:"math".into(),done:false};a.put(&mut tx,&n.to_be_bytes(),&row).unwrap();b.put(&mut tx,&n.to_be_bytes(),&row).unwrap();}
    let q=TypedQuery::new().select(Item::field_course()).limit(1);
    let mut seen=Vec::new();a.stream_project(&tx,&q,|r|{seen.push(r);Ok(true)}).unwrap();assert_eq!(seen.len(),1);
    assert!(a.project(&tx,&TypedQuery::new().max_bytes(1)).is_err());
    let r=TypedQuery::new().select(Item::field_course()).select(Item::field_due());
    let (strategy,rows)=join_collections(&tx,&a,&b,&JoinQuery{left:&q,right:&r,left_column:0,right_column:0,max_rows:10,max_bytes:4096}).unwrap();
    assert_eq!(strategy,JoinStrategy::PersistentIndex);assert_eq!(rows.len(),3);
}

#[test]
fn covering_and_persistent_statistics(){
    use calamus::{plan::TypedQuery,expr::FieldPredicate};
    let db=Database::default();let mut t=db.begin().unwrap();
    let c=ManagedCollection::create(&mut t,"stats","item-v1",ItemCodec,vec![unique()]).unwrap();
    for i in 0..8i64{c.put(&mut t,&i.to_be_bytes(),&Item{due:i,course:"math".into(),done:false}).unwrap();}
    let stats=c.analyze(&mut t,8,100000).unwrap();assert_eq!(stats.rows,8);assert_eq!(stats.fields["due"].distinct_sample,8);
    assert_eq!(c.verify_indexes(&t,10,100000).unwrap(),8);
    t.commit().unwrap();let t=db.begin().unwrap();assert_eq!(c.statistics(&t).unwrap(),Some(stats));
    let q=TypedQuery::new().filter(Item::field_course().eq("math".into()).and(Item::field_due().ge(5))).select(Item::field_due()).order_by(Item::field_due(),true);
    assert_eq!(c.project(&t,&q).unwrap(),vec![vec![Scalar::I64(7)],vec![Scalar::I64(6)],vec![Scalar::I64(5)]]);
}
