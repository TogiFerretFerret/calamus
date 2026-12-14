//! File-backed device. Unix uses native positional I/O; other targets retain serialized cursor I/O.

use crate::PageDevice;
use calamus_types::PageId;
use std::{fs::{File, OpenOptions}, io, path::Path};

#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(not(unix))]
use std::{io::{Read, Seek, SeekFrom, Write}, sync::Mutex};

pub struct FileDevice {
    size: usize,
    #[cfg(unix)]
    file: File,
    #[cfg(not(unix))]
    file: Mutex<File>,
}

impl FileDevice {
    /// Open or create a file without truncating existing contents.
    /// Partial trailing pages are allowed for recovery; reads of them fail.
    /// Holds an exclusive advisory OS file lock for the device lifetime.
    pub fn open(path: impl AsRef<Path>, page_size: usize) -> io::Result<Self> {
        if page_size == 0 || u32::try_from(page_size).is_err() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid page size"));
        }
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path)?;
        Self::locked(file, page_size)
    }

    pub fn create_new(path: impl AsRef<Path>, page_size: usize) -> io::Result<Self> {
        Self::validate_size(page_size)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_WRITE_THROUGH requests file-data and NTFS metadata write-through.
            options.custom_flags(0x8000_0000);
        }
        let file = options.open(path)?;
        Self::locked(file, page_size)
    }

    pub fn open_existing(path: impl AsRef<Path>, page_size: usize) -> io::Result<Self> {
        Self::validate_size(page_size)?;
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        Self::locked(file, page_size)
    }

    /// Request persistence of the parent directory entry. On Windows this
    /// is a best-effort request: not all filesystems accept directory flushes.
    pub fn sync_parent_directory(path: impl AsRef<Path>) -> io::Result<()> {
        let parent = path.as_ref().parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        #[cfg(unix)]
        { File::open(parent)?.sync_all() }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_BACKUP_SEMANTICS permits opening a directory.
            OpenOptions::new().read(true).write(true).custom_flags(0x0200_0000).open(parent)?.sync_all()
        }
        #[cfg(not(any(unix, windows)))]
        { let _ = parent; Err(io::Error::new(io::ErrorKind::Unsupported, "directory sync unsupported")) }
    }

    fn locked(file: File, size: usize) -> io::Result<Self> {
        file.try_lock().map_err(io::Error::other)?;
        Ok(Self { size, #[cfg(unix)] file, #[cfg(not(unix))] file: Mutex::new(file) })
    }

    fn validate_size(page_size: usize) -> io::Result<()> {
        if page_size == 0 || u32::try_from(page_size).is_err() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid page size"));
        }
        Ok(())
    }

    fn offset(&self, id: PageId, actual: usize) -> io::Result<u64> {
        if actual != self.size {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "incorrect page size"));
        }
        let offset = id.byte_offset(self.size as u32)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "page offset overflow"))?;
        offset.checked_add(self.size as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "page end overflow"))?;
        Ok(offset)
    }
}

impl PageDevice for FileDevice {
    fn page_size(&self) -> usize {
        self.size
    }

    fn read_page(&self, id: PageId, out: &mut [u8]) -> io::Result<()> {
        let offset = self.offset(id, out.len())?;
        #[cfg(unix)] { self.file.read_exact_at(out, offset) }
        #[cfg(not(unix))] { let mut file = self.file.lock().map_err(|_| io::Error::other("file lock poisoned"))?; file.seek(SeekFrom::Start(offset))?; file.read_exact(out) }
    }

    fn write_page(&self, id: PageId, page: &[u8]) -> io::Result<()> {
        let offset = self.offset(id, page.len())?;
        #[cfg(unix)] { self.file.write_all_at(page, offset) }
        #[cfg(not(unix))] { let mut file = self.file.lock().map_err(|_| io::Error::other("file lock poisoned"))?; file.seek(SeekFrom::Start(offset))?; file.write_all(page) }
    }

    fn flush(&self) -> io::Result<()> {
        #[cfg(unix)] { self.file.sync_all() }
        #[cfg(not(unix))] { self.file.lock().map_err(|_| io::Error::other("file lock poisoned"))?.sync_all() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopen_reads_flushed_page() {
        let mut path = std::env::temp_dir();
        path.push(format!("calamus-file-test-{}-{}.db", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        {
            let device = FileDevice::open(&path, 4).unwrap();
            device.write_page(PageId(0), b"test").unwrap();
            device.flush().unwrap();
        }
        {
            let device = FileDevice::open(&path, 4).unwrap();
            let mut out = [0; 4];
            device.read_page(PageId(0), &mut out).unwrap();
            assert_eq!(&out, b"test");
            assert_eq!(device.read_page(PageId(1), &mut out).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        }
        std::fs::remove_file(path).unwrap();
    }
}
