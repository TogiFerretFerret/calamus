#![no_main]
use libfuzzer_sys::fuzz_target;
use calamus::{format,io::{MemoryDevice,PageDevice},tree::{Tree,Checkpoint},PageId,Generation};
fuzz_target!(|data:&[u8]|{
    if data.is_empty()||data.len()>224{return}
    let dev=MemoryDevice::new(256).unwrap();
    let mut page=[0;256];
    let kind=20+u16::from(data[0]&1);
    format::encode(&mut page,format::Header{kind,id:PageId(2),generation:Generation(1)},&data[1..]).unwrap();
    dev.write_page(PageId(2),&page).unwrap();
    let checkpoint=Checkpoint{root:Some(PageId(2)),len:1,next_page:PageId(3),next_epoch:Generation(2)};
    if let Ok(tree)=Tree::reopen(dev,checkpoint){
        let _=tree.get(b"key");let _=tree.scan().take(128).collect::<Result<Vec<_>,_>>();
    }
});
