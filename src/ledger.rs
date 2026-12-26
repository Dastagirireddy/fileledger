use crate::hasher::Hasher;
use crate::store::FileMeta;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    pub hash: String,
    pub size: u64,
    pub mtime_ms: u64,
    pub line_count: usize,
    pub is_text: bool,
}

impl FileRecord {
    pub fn from_bytes(bytes: &[u8], meta: FileMeta, hasher: &dyn Hasher) -> Self {
        let text = std::str::from_utf8(bytes).ok();
        FileRecord {
            hash: hasher.hash_hex(bytes),
            size: bytes.len() as u64,
            mtime_ms: meta.mtime_ms,
            line_count: text.map(|t| t.lines().count()).unwrap_or(0),
            is_text: text.is_some(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Stats {
    pub files: usize,
    pub sessions: usize,
    pub total_lines: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    pub path: String,
    pub hash: String,
    pub size: u64,
    pub line_count: usize,
    pub is_text: bool,
}

#[derive(Debug, Clone)]
struct SessionFile {
    hash: String,
    ranges: Vec<(usize, usize)>,
    first_turn: u32,
}

#[derive(Debug, Clone, Default)]
struct SessionState {
    turn: u32,
    files: HashMap<PathBuf, SessionFile>,
}

#[derive(Default)]
struct State {
    files: HashMap<PathBuf, FileRecord>,
    sessions: HashMap<String, SessionState>,
}

#[derive(Default)]
pub struct Ledger {
    state: RwLock<State>,
}

impl Ledger {
    pub fn replace(&self, files: HashMap<PathBuf, FileRecord>) {
        let mut st = self.state.write();
        st.files = files;
        st.sessions.clear();
    }

    pub fn update(&self, path: &Path, rec: FileRecord) -> bool {
        let mut st = self.state.write();
        let changed = st
            .files
            .get(path)
            .map(|old| old.hash != rec.hash)
            .unwrap_or(true);
        if changed {
            st.files.insert(path.to_path_buf(), rec);
            for s in st.sessions.values_mut() {
                s.files.remove(path);
            }
        }
        changed
    }

    pub fn remove(&self, path: &Path) -> bool {
        let mut st = self.state.write();
        let existed = st.files.remove(path).is_some();
        for s in st.sessions.values_mut() {
            s.files.remove(path);
        }
        existed
    }

    pub fn claim_read(
        &self,
        session_id: &str,
        path: &Path,
        hash: &str,
        start: usize,
        end: usize,
    ) -> Option<u32> {
        let mut st = self.state.write();
        let session = st.sessions.entry(session_id.to_string()).or_default();
        session.turn += 1;
        let turn = session.turn;

        let covered = session
            .files
            .get(path)
            .filter(|sf| sf.hash == hash)
            .and_then(|sf| {
                sf.ranges
                    .iter()
                    .find(|(a, b)| *a <= start && end <= *b)
                    .map(|_| sf.first_turn)
            });
        if covered.is_some() {
            return covered;
        }

        let entry = session
            .files
            .entry(path.to_path_buf())
            .or_insert_with(|| SessionFile {
                hash: hash.to_string(),
                ranges: Vec::new(),
                first_turn: turn,
            });
        if entry.hash != hash {
            entry.hash = hash.to_string();
            entry.ranges.clear();
            entry.first_turn = turn;
        }
        entry.ranges.push((start, end));
        entry.ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(entry.ranges.len());
        for (a, b) in entry.ranges.drain(..) {
            if let Some(last) = merged.last_mut() {
                if a <= last.1 + 1 {
                    last.1 = last.1.max(b);
                    continue;
                }
            }
            merged.push((a, b));
        }
        entry.ranges = merged;
        None
    }

    pub fn files_sorted(&self) -> Vec<(PathBuf, FileRecord)> {
        let st = self.state.read();
        let mut out: Vec<(PathBuf, FileRecord)> = st
            .files
            .iter()
            .map(|(p, r)| (p.clone(), r.clone()))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn file_paths_sorted(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.state.read().files.keys().cloned().collect();
        paths.sort();
        paths
    }

    pub fn stats(&self) -> Stats {
        let st = self.state.read();
        Stats {
            files: st.files.len(),
            sessions: st.sessions.len(),
            total_lines: st.files.values().map(|f| f.line_count).sum(),
        }
    }
}
