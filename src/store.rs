use std::io;
use std::path::{Path, PathBuf};

#[cfg(feature = "os-store")]
use std::fs;
#[cfg(feature = "os-store")]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(feature = "os-store")]
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, Default)]
pub struct FileMeta {
    pub mtime_ms: u64,
    pub size: u64,
}

pub trait FileStore: Send + Sync {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>>;
    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    fn meta(&self, path: &Path) -> io::Result<FileMeta>;
    fn list_files(
        &self,
        root: &Path,
        ignored_dirs: &[String],
        ignored_files: &[String],
    ) -> Vec<PathBuf>;
}

#[cfg(feature = "os-store")]
#[derive(Debug, Default, Clone, Copy)]
pub struct OsFileStore;

#[cfg(feature = "os-store")]
fn mtime_ms(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(feature = "os-store")]
impl FileStore for OsFileStore {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(path)
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        atomic_write(path, bytes)
    }

    fn meta(&self, path: &Path) -> io::Result<FileMeta> {
        let meta = fs::metadata(path)?;
        Ok(FileMeta {
            mtime_ms: mtime_ms(&meta),
            size: meta.len(),
        })
    }

    fn list_files(
        &self,
        root: &Path,
        ignored_dirs: &[String],
        ignored_files: &[String],
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in WalkDir::new(root)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                !(e.file_type().is_dir() && ignored_dirs.iter().any(|d| d == name.as_ref()))
            })
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if ignored_files.iter().any(|f| f == name.as_ref()) {
                continue;
            }
            out.push(entry.path().to_path_buf());
        }
        out.sort();
        out
    }
}

#[cfg(feature = "os-store")]
fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(".{file_name}.tmp.{}.{nanos}", std::process::id()));
    let result = (|| -> io::Result<()> {
        fs::write(&tmp, bytes)?;
        let f = fs::File::open(&tmp)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
