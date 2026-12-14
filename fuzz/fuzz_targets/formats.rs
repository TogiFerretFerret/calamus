#![no_main]
use libfuzzer_sys::fuzz_target;
use calamus::{codec::Codec,format,catalog::Descriptor,proto::WireCodec};
fuzz_target!(|data:&[u8]|{
    let _=format::decode(data);
    if let Ok(d)=Descriptor::decode(data){let bytes=d.encode().unwrap();assert_eq!(Descriptor::decode(&bytes).unwrap(),d);}
    if let Ok(m)=WireCodec.decode(data){let bytes=WireCodec.encode(&m).unwrap();assert_eq!(WireCodec.decode(&bytes).unwrap(),m);}
});
