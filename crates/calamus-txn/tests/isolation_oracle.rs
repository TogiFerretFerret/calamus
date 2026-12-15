//! Independent bounded serial-witness checker over actual engine histories.
use calamus_txn::{Database,Isolation};
use calamus_tree::Tree;
use std::collections::BTreeMap;
#[derive(Clone,Debug)]
struct Observation{read:u8,write:u8,seen:Option<u8>,old:Option<u8>,value:u8}
fn witness(history:&[Observation],state:&BTreeMap<u8,u8>,actual:&BTreeMap<u8,u8>)->bool{
    if history.is_empty(){return state==actual}
    for (i,t) in history.iter().enumerate(){
        if state.get(&t.read).copied()!=t.seen||state.get(&t.write).copied()!=t.old{continue}
        let mut next=state.clone();next.insert(t.write,t.value);
        let mut rest=history.to_vec();rest.remove(i);
        if witness(&rest,&next,actual){return true}
    }
    false
}
#[test]
fn independent_serial_oracle_for_staggered_snapshots(){
    for isolation in [Isolation::CommitOrder,Isolation::ExperimentalMvsg]{
        for mask in 0..256u16{
            let db=Database::with_isolation(Tree::default(),isolation).unwrap();
            let mut accepted=Vec::new();
            let mut a=db.begin().unwrap();let mut b=db.begin().unwrap();
            let observe=|tx:&mut calamus_txn::Transaction,i:usize|{
                let read=((mask>>(2*i))&1) as u8;let write=((mask>>(2*i+1))&1) as u8;
                let seen=tx.get(&[read]).unwrap().map(|v|v[0]);
                let value=i as u8+1;let old=tx.put(vec![write],vec![value]).unwrap().map(|v|v[0]);
                Observation{read,write,seen,old,value}
            };
            let oa=observe(&mut a,0);let ob=observe(&mut b,1);
            if b.commit().is_ok(){accepted.push(ob);}
            let mut c=db.begin().unwrap();let oc=observe(&mut c,2);
            if a.commit().is_ok(){accepted.push(oa);}
            let mut d=db.begin().unwrap();let od=observe(&mut d,3);
            if d.commit().is_ok(){accepted.push(od);}
            if c.commit().is_ok(){accepted.push(oc);}
            let actual=db.snapshot().unwrap().tree().scan().map(|r|{let(k,v)=r.unwrap();(k[0],v[0])}).collect();
            assert!(witness(&accepted,&BTreeMap::new(),&actual),"{isolation:?} {mask}: {accepted:?}");
        }
    }
}
