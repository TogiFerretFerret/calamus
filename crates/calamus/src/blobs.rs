//! Immutable external blob files. Publish bytes before committing references.
//! Failed transactions can leave orphan files; no automatic deletion is safe.
use std::{fs::{self,OpenOptions},io::{self,Read,Write},path::{Path,PathBuf}};
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub struct BlobRef{pub id:[u8;16],pub len:u64,pub crc32c:u32}
impl BlobRef{
    pub fn encode(self)->[u8;28]{let mut b=[0;28];b[..16].copy_from_slice(&self.id);b[16..24].copy_from_slice(&self.len.to_le_bytes());b[24..].copy_from_slice(&self.crc32c.to_le_bytes());b}
    pub fn decode(b:&[u8])->Option<Self>{if b.len()!=28{return None}Some(Self{id:b[..16].try_into().ok()?,len:u64::from_le_bytes(b[16..24].try_into().ok()?),crc32c:u32::from_le_bytes(b[24..].try_into().ok()?)})}
}
#[derive(Debug)]
pub enum BlobError{Io(io::Error),TooLarge,Corrupt}
impl From<io::Error> for BlobError{fn from(e:io::Error)->Self{Self::Io(e)}}
pub struct BlobStore{root:PathBuf}
impl BlobStore{
    /// Directory must be application-controlled and not concurrently modified
    /// outside this API. Existing blob identifiers are never overwritten.
    pub fn open(root:impl AsRef<Path>)->Result<Self,BlobError>{let root=root.as_ref().to_path_buf();if !fs::metadata(&root)?.is_dir(){return Err(io::Error::new(io::ErrorKind::InvalidInput,"blob root must be a pre-provisioned directory").into())}Ok(Self{root})}
    fn path(&self,id:[u8;16])->PathBuf{use std::fmt::Write as _;let mut name=String::with_capacity(32);for b in id{write!(&mut name,"{b:02x}").expect("string write");}self.root.join(name)}
    pub fn put(&self,id:[u8;16],bytes:&[u8])->Result<BlobRef,BlobError>{
        let destination=self.path(id);
        let staging=destination.with_extension(format!("tmp-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()));
        let mut options=OpenOptions::new();options.write(true).create_new(true);
        #[cfg(windows)]{use std::os::windows::fs::OpenOptionsExt;options.custom_flags(0x8000_0000);}
        let mut file=options.open(&staging)?;
        let result=(||{file.write_all(bytes)?;file.sync_all()?;drop(file);fs::hard_link(&staging,&destination)?;
            // Fail closed when the filesystem cannot confirm the directory flush.
            crate::io::FileDevice::sync_parent_directory(&destination)?;
            Ok(BlobRef{id,len:bytes.len() as u64,crc32c:crate::format::crc32c(bytes)})
        })();
        let _=fs::remove_file(staging);result
    }
    pub fn read(&self,reference:BlobRef,max_bytes:usize)->Result<Vec<u8>,BlobError>{
        let len=usize::try_from(reference.len).map_err(|_|BlobError::TooLarge)?;
        if len>max_bytes{return Err(BlobError::TooLarge)}
        let file=fs::File::open(self.path(reference.id))?;
        if file.metadata()?.len()!=reference.len{return Err(BlobError::Corrupt)}
        let mut bytes=Vec::with_capacity(len);
        file.take(reference.len.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len()!=len||crate::format::crc32c(&bytes)!=reference.crc32c{return Err(BlobError::Corrupt)}Ok(bytes)
    }
}
