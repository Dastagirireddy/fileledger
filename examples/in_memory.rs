use fileledger::config::Config;
use fileledger::engine::{ReadResponse, Runtime};
use fileledger::hasher::Blake3Hasher;
use fileledger::store::{FileMeta, FileStore};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct MemoryStore {
    files: Mutex<HashMap<PathBuf, Vec<u8>>>,
}

impl FileStore for MemoryStore {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.files
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing"))
    }

    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.files
            .lock()
            .unwrap()
            .insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn meta(&self, path: &Path) -> io::Result<FileMeta> {
        let files = self.files.lock().unwrap();
        let bytes = files
            .get(path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "missing"))?;
        Ok(FileMeta {
            mtime_ms: 0,
            size: bytes.len() as u64,
        })
    }

    fn list_files(
        &self,
        root: &Path,
        ignored_dirs: &[String],
        ignored_files: &[String],
    ) -> Vec<PathBuf> {
        let files = self.files.lock().unwrap();
        let mut out: Vec<PathBuf> = files
            .keys()
            .filter(|path| {
                let Ok(rel) = path.strip_prefix(root) else {
                    return false;
                };
                let parts: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                let Some((last, dirs)) = parts.split_last() else {
                    return false;
                };
                !dirs.iter().any(|d| ignored_dirs.contains(d))
                    && !ignored_files.contains(last)
            })
            .cloned()
            .collect();
        out.sort();
        out
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let store = Arc::new(MemoryStore::default());
    let root = Path::new("/workspace");
    store.write_atomic(
        &root.join("src/lib.rs"),
        b"pub fn answer() -> u32 {\n    42\n}\n",
    )?;
    store.write_atomic(&root.join("README.md"), b"# Demo\n")?;

    let runtime = Runtime::with_parts(
        Config::new(root),
        store,
        Arc::new(Blake3Hasher::new(8)),
    );

    let stats = runtime.scan();
    println!("indexed {} files ({} lines)", stats.files, stats.total_lines);

    match runtime.read_lines("s1", "src/lib.rs", 1, 3)? {
        ReadResponse::Lines { content, hash, .. } => {
            println!("hash {hash}\n{content}");
        }
        ReadResponse::Stub { message, .. } => println!("{message}"),
    }

    let hits = runtime.search("42", None)?;
    println!("search hits: {}", hits.hits.len());
    Ok(())
}
