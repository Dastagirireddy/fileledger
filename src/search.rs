use crate::store::FileStore;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub path: String,
    pub line: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchResponse {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub truncated: bool,
}

pub fn search_files(
    store: &dyn FileStore,
    root: &Path,
    files: &[PathBuf],
    query: &str,
    limit: usize,
    snippet_max_chars: usize,
) -> SearchResponse {
    let limit = limit.max(1);
    let results: Mutex<Vec<(usize, Vec<SearchHit>)>> = Mutex::new(Vec::new());
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(files.len().max(1));

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut local: Vec<(usize, Vec<SearchHit>)> = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= files.len() {
                        break;
                    }
                    let path = &files[i];
                    let Ok(bytes) = store.read(path) else {
                        continue;
                    };
                    let Ok(text) = String::from_utf8(bytes) else {
                        continue;
                    };
                    let rel = path
                        .strip_prefix(root)
                        .unwrap_or(path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    let mut hits = Vec::new();
                    for (line_no, line) in text.lines().enumerate() {
                        if line.contains(query) {
                            let snippet: String =
                                line.trim().chars().take(snippet_max_chars).collect();
                            hits.push(SearchHit {
                                path: rel.clone(),
                                line: line_no + 1,
                                snippet,
                            });
                            if hits.len() > limit {
                                break;
                            }
                        }
                    }
                    if !hits.is_empty() {
                        local.push((i, hits));
                    }
                }
                results.lock().unwrap().extend(local);
            });
        }
    });

    let mut per_file = results.into_inner().unwrap();
    per_file.sort_by_key(|(i, _)| *i);
    let mut hits = Vec::new();
    let mut truncated = false;
    'outer: for (_, file_hits) in per_file {
        for hit in file_hits {
            if hits.len() >= limit {
                truncated = true;
                break 'outer;
            }
            hits.push(hit);
        }
    }
    SearchResponse {
        query: query.to_string(),
        hits,
        truncated,
    }
}
