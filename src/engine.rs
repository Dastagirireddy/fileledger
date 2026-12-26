use crate::config::Config;
#[cfg(feature = "os-store")]
use crate::hasher::Blake3Hasher;
use crate::hasher::Hasher;
use crate::ledger::{FileRecord, Ledger};
use crate::scanner::{ScanStats, scan_workspace_incremental};
use crate::search::{search_files, SearchResponse};
#[cfg(feature = "os-store")]
use crate::store::OsFileStore;
use crate::store::{FileMeta, FileStore};
use crate::symbols::{SymbolRegistry, SymbolSpan};
use serde::Serialize;
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub use crate::ledger::{FileEntry, Stats};

#[derive(Debug)]
pub enum RuntimeError {
    NotFound(String),
    InvalidInput(String),
    Io(io::Error),
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuntimeError::NotFound(p) => write!(f, "not found: {p}"),
            RuntimeError::InvalidInput(m) => write!(f, "invalid input: {m}"),
            RuntimeError::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<io::Error> for RuntimeError {
    fn from(e: io::Error) -> Self {
        RuntimeError::Io(e)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReadResponse {
    Lines {
        path: String,
        hash: String,
        start: usize,
        end: usize,
        line_count: usize,
        content: String,
    },
    Stub {
        path: String,
        hash: String,
        start: usize,
        end: usize,
        first_turn: u32,
        message: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct PatchResponse {
    pub ok: bool,
    pub path: String,
    pub new_hash: String,
    pub line_count: usize,
    pub diff_lines: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct WriteResponse {
    pub ok: bool,
    pub path: String,
    pub hash: String,
    pub line_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutlineResponse {
    pub path: String,
    pub hash: String,
    pub line_count: usize,
    pub symbols: Vec<SymbolSpan>,
}

pub use crate::search::SearchHit;

pub trait ReadOps: Send + Sync {
    fn read_lines(
        &self,
        session_id: &str,
        rel: &str,
        start: usize,
        end: usize,
    ) -> Result<ReadResponse, RuntimeError>;
    fn outline(&self, rel: &str) -> Result<OutlineResponse, RuntimeError>;
    fn config(&self) -> &Config;
}

pub trait MutateOps: Send + Sync {
    fn patch_file(
        &self,
        session_id: &str,
        rel: &str,
        old_str: &str,
        new_str: &str,
    ) -> Result<PatchResponse, RuntimeError>;
    fn write_file(&self, session_id: &str, rel: &str, content: &str)
    -> Result<WriteResponse, RuntimeError>;
}

pub trait SearchOps: Send + Sync {
    fn search(&self, query: &str, max_hits: Option<usize>)
    -> Result<SearchResponse, RuntimeError>;
}

pub trait AdminOps: Send + Sync {
    fn stats(&self) -> Stats;
    fn files(&self) -> Vec<FileEntry>;
    fn reset(&self) -> ScanStats;
}

pub struct Runtime {
    config: Config,
    store: Arc<dyn FileStore>,
    hasher: Arc<dyn Hasher>,
    symbols: SymbolRegistry,
    ledger: Ledger,
}

impl Runtime {
    #[cfg(feature = "os-store")]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_config(Config::new(root))
    }

    #[cfg(feature = "os-store")]
    pub fn with_config(config: Config) -> Self {
        let hasher = Arc::new(Blake3Hasher::new(config.hash_hex_bytes));
        Self::with_parts(config, Arc::new(OsFileStore), hasher)
    }

    pub fn with_parts(
        config: Config,
        store: Arc<dyn FileStore>,
        hasher: Arc<dyn Hasher>,
    ) -> Self {
        Runtime {
            config,
            store,
            hasher,
            symbols: SymbolRegistry::new(),
            ledger: Ledger::default(),
        }
    }

    pub fn with_symbols(mut self, symbols: SymbolRegistry) -> Self {
        self.symbols = symbols;
        self
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn root(&self) -> &Path {
        &self.config.root
    }

    fn resolve(&self, rel: &str) -> Result<PathBuf, RuntimeError> {
        if rel.trim().is_empty() {
            return Err(RuntimeError::InvalidInput("path is empty".into()));
        }
        let p = Path::new(rel);
        if p.is_absolute() {
            return Err(RuntimeError::InvalidInput(
                "absolute paths are not allowed".into(),
            ));
        }
        let mut clean = PathBuf::new();
        for c in p.components() {
            match c {
                Component::Normal(s) => clean.push(s),
                Component::CurDir => {}
                _ => {
                    return Err(RuntimeError::InvalidInput(
                        "path escapes workspace root".into(),
                    ));
                }
            }
        }
        if clean.as_os_str().is_empty() {
            return Err(RuntimeError::InvalidInput("invalid path".into()));
        }
        Ok(self.config.root.join(clean))
    }

    fn rel_string(&self, path: &Path) -> String {
        let rel = path.strip_prefix(&self.config.root).unwrap_or(path);
        rel.to_string_lossy().replace('\\', "/")
    }

    fn is_ignored_path(&self, path: &Path) -> bool {
        let Ok(rel) = path.strip_prefix(&self.config.root) else {
            return true;
        };
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        if parts.is_empty() {
            return true;
        }
        let last = parts.len() - 1;
        for (i, name) in parts.iter().enumerate() {
            if i < last && self.config.ignored_dirs.iter().any(|d| d == name) {
                return true;
            }
            if i == last {
                if self.config.ignored_files.iter().any(|f| f == name) {
                    return true;
                }
                if name.starts_with('.') && name.contains(".tmp.") {
                    return true;
                }
            }
        }
        false
    }

    pub fn reindex_paths(&self, paths: &[PathBuf]) -> usize {
        let mut changed = 0;
        for path in paths {
            if self.is_ignored_path(path) {
                continue;
            }
            match self.store.meta(path) {
                Ok(meta) => {
                    if self.config.max_file_bytes > 0 && meta.size > self.config.max_file_bytes {
                        if self.ledger.remove(path) {
                            changed += 1;
                        }
                        continue;
                    }
                    let Ok(bytes) = self.store.read(path) else {
                        continue;
                    };
                    let rec = FileRecord::from_bytes(&bytes, meta, self.hasher.as_ref());
                    if self.ledger.update(path, rec) {
                        changed += 1;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    if self.ledger.remove(path) {
                        changed += 1;
                    }
                }
                Err(_) => {}
            }
        }
        changed
    }

    pub fn scan(&self) -> ScanStats {
        self.scan_with_previous(&HashMap::new())
    }

    pub fn scan_with_previous(&self, previous: &HashMap<PathBuf, FileRecord>) -> ScanStats {
        let (files, stats) = scan_workspace_incremental(
            self.store.as_ref(),
            self.hasher.as_ref(),
            &self.config,
            previous,
        );
        self.ledger.replace(files);
        stats
    }

    pub fn records(&self) -> HashMap<PathBuf, FileRecord> {
        self.ledger.files_sorted().into_iter().collect()
    }

    fn sync_record(&self, path: &Path, bytes: &[u8], meta: Option<FileMeta>) -> FileRecord {
        let rec = FileRecord::from_bytes(bytes, meta.unwrap_or_default(), self.hasher.as_ref());
        self.ledger.update(path, rec.clone());
        rec
    }

    fn read_text(&self, path: &Path) -> Result<(Vec<u8>, String), RuntimeError> {
        let bytes = self.store.read(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => RuntimeError::NotFound(self.rel_string(path)),
            _ => RuntimeError::Io(e),
        })?;
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| RuntimeError::InvalidInput("file is not valid UTF-8 text".into()))?;
        Ok((bytes, text))
    }

    pub fn read_lines(
        &self,
        session_id: &str,
        rel: &str,
        start: usize,
        end: usize,
    ) -> Result<ReadResponse, RuntimeError> {
        let path = self.resolve(rel)?;
        let meta = self.store.meta(&path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => RuntimeError::NotFound(rel.to_string()),
            _ => RuntimeError::Io(e),
        })?;
        let (bytes, text) = self.read_text(&path)?;
        let rec = self.sync_record(&path, &bytes, Some(meta));
        let hash = rec.hash;
        let line_count = rec.line_count;

        if line_count == 0 {
            return Ok(ReadResponse::Lines {
                path: rel.to_string(),
                hash,
                start: 1,
                end: 0,
                line_count: 0,
                content: String::new(),
            });
        }

        let start = start.max(1);
        if start > line_count {
            return Err(RuntimeError::InvalidInput(format!(
                "start line {start} exceeds line count {line_count}"
            )));
        }
        let requested_end = end.max(start);
        let end = requested_end.min((start + self.config.max_read_lines - 1).min(line_count));

        if let Some(first_turn) = self.ledger.claim_read(session_id, &path, &hash, start, end) {
            return Ok(ReadResponse::Stub {
                path: rel.to_string(),
                message: format!(
                    "[unchanged hash {hash}; already read lines {start}-{end} in turn {first_turn}]"
                ),
                hash,
                start,
                end,
                first_turn,
            });
        }

        let content = text
            .lines()
            .skip(start - 1)
            .take(end - start + 1)
            .enumerate()
            .map(|(i, l)| format!("{:>4}: {}", start + i, l))
            .collect::<Vec<_>>()
            .join("\n");

        Ok(ReadResponse::Lines {
            path: rel.to_string(),
            hash,
            start,
            end,
            line_count,
            content,
        })
    }

    pub fn patch_file(
        &self,
        _session_id: &str,
        rel: &str,
        old_str: &str,
        new_str: &str,
    ) -> Result<PatchResponse, RuntimeError> {
        if old_str.is_empty() {
            return Err(RuntimeError::InvalidInput("old_str must not be empty".into()));
        }
        let path = self.resolve(rel)?;
        let (_, text) = self.read_text(&path)?;
        let matches = text.matches(old_str).count();
        if matches == 0 {
            return Err(RuntimeError::InvalidInput(
                "old_str not found in file".into(),
            ));
        }
        if matches > 1 {
            return Err(RuntimeError::InvalidInput(format!(
                "old_str matched {matches} times; must be unique"
            )));
        }
        let new_text = text.replacen(old_str, new_str, 1);
        self.store.write_atomic(&path, new_text.as_bytes())?;
        let meta = self.store.meta(&path).ok();
        let rec = self.sync_record(&path, new_text.as_bytes(), meta);
        let diff_lines = old_str.lines().count() + new_str.lines().count();
        Ok(PatchResponse {
            ok: true,
            path: rel.to_string(),
            new_hash: rec.hash,
            line_count: rec.line_count,
            diff_lines,
        })
    }

    pub fn write_file(
        &self,
        _session_id: &str,
        rel: &str,
        content: &str,
    ) -> Result<WriteResponse, RuntimeError> {
        let path = self.resolve(rel)?;
        self.store.write_atomic(&path, content.as_bytes())?;
        let meta = self.store.meta(&path).ok();
        let rec = self.sync_record(&path, content.as_bytes(), meta);
        Ok(WriteResponse {
            ok: true,
            path: rel.to_string(),
            hash: rec.hash,
            line_count: rec.line_count,
        })
    }

    pub fn outline(&self, rel: &str) -> Result<OutlineResponse, RuntimeError> {
        let path = self.resolve(rel)?;
        let (bytes, text) = self.read_text(&path)?;
        let meta = self.store.meta(&path).ok();
        let rec = self.sync_record(&path, &bytes, meta);
        let symbols = self.symbols.extract(&path, &text);
        Ok(OutlineResponse {
            path: rel.to_string(),
            hash: rec.hash,
            line_count: rec.line_count,
            symbols,
        })
    }

    pub fn search(
        &self,
        query: &str,
        max_hits: Option<usize>,
    ) -> Result<SearchResponse, RuntimeError> {
        if query.is_empty() {
            return Err(RuntimeError::InvalidInput("query must not be empty".into()));
        }
        let limit = max_hits
            .unwrap_or(self.config.default_search_hits)
            .clamp(1, self.config.max_search_hits);
        let files: Vec<PathBuf> = self
            .ledger
            .files_sorted()
            .into_iter()
            .filter(|(_, rec)| rec.is_text)
            .map(|(path, _)| path)
            .collect();
        Ok(search_files(
            self.store.as_ref(),
            &self.config.root,
            &files,
            query,
            limit,
            self.config.snippet_max_chars,
        ))
    }

    pub fn stats(&self) -> Stats {
        self.ledger.stats()
    }

    pub fn files(&self) -> Vec<FileEntry> {
        self.ledger
            .files_sorted()
            .into_iter()
            .map(|(path, rec)| FileEntry {
                path: self.rel_string(&path),
                hash: rec.hash,
                size: rec.size,
                line_count: rec.line_count,
                is_text: rec.is_text,
            })
            .collect()
    }

    pub fn reset(&self) -> ScanStats {
        self.scan()
    }
}

impl ReadOps for Runtime {
    fn read_lines(
        &self,
        session_id: &str,
        rel: &str,
        start: usize,
        end: usize,
    ) -> Result<ReadResponse, RuntimeError> {
        Runtime::read_lines(self, session_id, rel, start, end)
    }

    fn outline(&self, rel: &str) -> Result<OutlineResponse, RuntimeError> {
        Runtime::outline(self, rel)
    }

    fn config(&self) -> &Config {
        Runtime::config(self)
    }
}

impl MutateOps for Runtime {
    fn patch_file(
        &self,
        session_id: &str,
        rel: &str,
        old_str: &str,
        new_str: &str,
    ) -> Result<PatchResponse, RuntimeError> {
        Runtime::patch_file(self, session_id, rel, old_str, new_str)
    }

    fn write_file(
        &self,
        session_id: &str,
        rel: &str,
        content: &str,
    ) -> Result<WriteResponse, RuntimeError> {
        Runtime::write_file(self, session_id, rel, content)
    }
}

impl SearchOps for Runtime {
    fn search(
        &self,
        query: &str,
        max_hits: Option<usize>,
    ) -> Result<SearchResponse, RuntimeError> {
        Runtime::search(self, query, max_hits)
    }
}

impl AdminOps for Runtime {
    fn stats(&self) -> Stats {
        Runtime::stats(self)
    }

    fn files(&self) -> Vec<FileEntry> {
        Runtime::files(self)
    }

    fn reset(&self) -> ScanStats {
        Runtime::reset(self)
    }
}
