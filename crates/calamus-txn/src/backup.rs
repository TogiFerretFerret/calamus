//! Online logical backup: pin a committed root and matching feed, rebuild a
//! compact file independently, then install a new destination without overwrite.
use crate::{Database,TxnError,Generation,Tree};
use std::{fs,path::Path,sync::atomic::{AtomicU64,Ordering}};
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct BackupReport{pub generation:Generation,pub records:usize,pub file_bytes:u64,pub namespace_synced:bool}
static NEXT:AtomicU64=AtomicU64::new(0);
struct Staging(std::path::PathBuf);
impl Drop for Staging{fn drop(&mut self){let _=fs::remove_file(&self.0);}}
impl Database{
    /// Copy a coherent snapshot into a fresh compact file, including retained
    /// change batches. The source remains online and destination must not exist.
    /// External blob files are not included.
    pub fn backup_to(&self,destination:impl AsRef<Path>)->Result<BackupReport,TxnError>{
        let destination=destination.as_ref();
        let (snapshot,(prefix,parts))={
            let state=self.state.lock().map_err(|_|TxnError::Poisoned)?;
            state.current.tree.ensure_usable()?;
            (state.current.clone(),state.history.encode_feed_segments()?)
        };
        if snapshot.generation==Generation(0)&&!snapshot.tree.is_empty(){return Err(TxnError::GenerationExhausted)}
        let parent=destination.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or_else(||Path::new("."));
        let temp=parent.join(format!(".calamus-backup-{}-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos(),NEXT.fetch_add(1,Ordering::Relaxed)));
        // Create the staging file exclusively before assuming cleanup ownership.
        let device=calamus_tree::new_backup_device(&temp)?;
        let staging=Staging(temp);
        let mut tree=Tree::create_durable(device)?;
        let mut failure=None;
        tree.bulk_load_sorted(snapshot.tree.scan().map_while(|row|match row{Ok(row)=>Some(row),Err(e)=>{failure=Some(e);None}}))?;
        if let Some(error)=failure{return Err(error.into())}
        if snapshot.generation.0!=0{tree.publish_feed_segments(Generation(1),snapshot.generation,&prefix,&parts)?;}
        let records=tree.len();drop(tree);
        let file_bytes=fs::metadata(&staging.0).map_err(TxnError::BackupIo)?.len();
        // Hard link is atomic create-if-absent on supported local filesystems.
        fs::hard_link(&staging.0,destination).map_err(TxnError::BackupIo)?;
        let namespace_synced=calamus_tree::sync_backup_parent(destination).is_ok();
        Ok(BackupReport{generation:snapshot.generation,records,file_bytes,namespace_synced})
    }
}
