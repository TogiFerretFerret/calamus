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
