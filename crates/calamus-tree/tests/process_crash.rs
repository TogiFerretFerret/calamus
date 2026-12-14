//! Real-file abrupt process exits, not physical power-loss certification.
use calamus_tree::Tree;
use calamus_io::{FileDevice,PageDevice};
use calamus_types::{Generation,PageId};
use std::{io,process::Command,sync::atomic::{AtomicUsize,Ordering}};

struct ExitDevice{file:FileDevice,phase:usize,flushes:AtomicUsize}
impl PageDevice for ExitDevice{
    fn page_size(&self)->usize{self.file.page_size()}
    fn read_page(&self,id:PageId,out:&mut[u8])->io::Result<()>{self.file.read_page(id,out)}
    fn write_page(&self,id:PageId,page:&[u8])->io::Result<()>{
        if self.phase==1&&id.0>=2{std::process::exit(73)}
        self.file.write_page(id,page)?;
        if self.phase==4&&id.0<2{std::process::exit(73)}
        Ok(())
    }
    fn flush(&self)->io::Result<()>{
        let n=self.flushes.fetch_add(1,Ordering::Relaxed)+1;
        if self.phase==2&&n==1{std::process::exit(73)}
        self.file.flush()?;
        if (self.phase==3&&n==1)||(self.phase==5&&n==2){std::process::exit(73)}
        Ok(())
    }
}
#[test]
fn crash_worker(){
    let Some(path)=std::env::var_os("CALAMUS_CRASH_CHILD") else{return};
    let phase=std::env::var("CALAMUS_CRASH_PHASE").unwrap().parse().unwrap();
    let file=FileDevice::open_existing(path,4096).unwrap();
    let mut tree=Tree::recover(ExitDevice{file,phase,flushes:AtomicUsize::new(0)}).unwrap();
    tree.insert(b"key".to_vec(),vec![2;16000]).unwrap();
    tree.publish(Generation(2)).unwrap();
    panic!("expected abrupt exit");
}
#[test]
fn subprocess_exit_at_real_file_boundaries(){
    for phase in 1..=5{
        let path=std::env::temp_dir().join(format!("calamus-crash-{}-{phase}-{}.db",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        {
            let mut tree=Tree::create_file(&path).unwrap();tree.insert(b"key".to_vec(),vec![1;16000]).unwrap();tree.publish(Generation(1)).unwrap();
        }
        let result=Command::new(std::env::current_exe().unwrap()).args(["--exact","crash_worker","--nocapture"])
            .env("CALAMUS_CRASH_CHILD",&path).env("CALAMUS_CRASH_PHASE",phase.to_string()).output().unwrap();
        assert_eq!(result.status.code(),Some(73),"{}",String::from_utf8_lossy(&result.stderr));
        let tree=Tree::open_file(&path).unwrap();let generation=tree.durable_generation().unwrap().unwrap().0;
        if phase<=3{assert_eq!(generation,1);}
        if phase==5{assert_eq!(generation,2);}
        assert!((1..=2).contains(&generation));
        assert_eq!(tree.get(b"key").unwrap(),Some(vec![generation as u8;16000]));
        drop(tree);std::fs::remove_file(path).unwrap();
    }
}
