use crate::config::Config;
use crate::hasher::Hasher;
use crate::ledger::FileRecord;
use crate::store::FileStore;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug, Clone, Serialize)]
pub struct ScanStats {
    pub files: usize,
    pub text_files: usize,
    pub total_lines: usize,
    pub elapsed_ms: u128,
}

/// Reuses `previous` records whose size, mtime and hash length still match,
/// avoiding re-reads and re-hashing on incremental scans.
pub fn scan_workspace_incremental(
    store: &dyn FileStore,
    hasher: &dyn Hasher,
    config: &Config,
    previous: &HashMap<PathBuf, FileRecord>,
) -> (HashMap<PathBuf, FileRecord>, ScanStats) {
    let t = Instant::now();
    let paths = store.list_files(&config.root, &config.ignored_dirs, &config.ignored_files);
    let expected_hash_len = hasher.hex_bytes() * 2;
    let max_bytes = config.max_file_bytes;

    let process = |path: &PathBuf| -> Option<(PathBuf, FileRecord)> {
        let Ok(meta) = store.meta(path) else {
            return None;
        };
        if max_bytes > 0 && meta.size > max_bytes {
            return None;
        }
        if let Some(prev) = previous.get(path) {
            if prev.mtime_ms == meta.mtime_ms
                && prev.size == meta.size
                && prev.hash.len() == expected_hash_len
            {
                return Some((path.clone(), prev.clone()));
            }
        }
        let bytes = store.read(path).ok()?;
        if max_bytes > 0 && bytes.len() as u64 > max_bytes {
            return None;
        }
        Some((path.clone(), FileRecord::from_bytes(&bytes, meta, hasher)))
    };

    let records: Mutex<Vec<(PathBuf, FileRecord)>> = Mutex::new(Vec::with_capacity(paths.len()));
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(paths.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut local = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= paths.len() {
                        break;
                    }
                    if let Some(rec) = process(&paths[i]) {
                        local.push(rec);
                    }
                }
                records.lock().unwrap().extend(local);
            });
        }
    });

    let files: HashMap<PathBuf, FileRecord> = records.into_inner().unwrap().into_iter().collect();
    let text_files = files.values().filter(|f| f.is_text).count();
    let total_lines: usize = files.values().map(|f| f.line_count).sum();
    let stats = ScanStats {
        files: files.len(),
        text_files,
        total_lines,
        elapsed_ms: t.elapsed().as_millis(),
    };
    (files, stats)
}

pub fn scan_workspace(
    store: &dyn FileStore,
    hasher: &dyn Hasher,
    config: &Config,
) -> (HashMap<PathBuf, FileRecord>, ScanStats) {
    scan_workspace_incremental(store, hasher, config, &HashMap::new())
}
