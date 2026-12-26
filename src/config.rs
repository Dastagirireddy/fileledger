use std::path::PathBuf;

pub const DEFAULT_MAX_READ_LINES: usize = 200;
pub const DEFAULT_SEARCH_HITS: usize = 50;
pub const MAX_SEARCH_HITS: usize = 200;
pub const DEFAULT_HASH_HEX_BYTES: usize = 8;
pub const DEFAULT_SNIPPET_MAX_CHARS: usize = 160;
pub const DEFAULT_MAX_FILE_BYTES: u64 = 0;

#[derive(Debug, Clone)]
pub struct Config {
    pub root: PathBuf,
    pub ignored_dirs: Vec<String>,
    pub ignored_files: Vec<String>,
    pub max_read_lines: usize,
    pub default_search_hits: usize,
    pub max_search_hits: usize,
    pub hash_hex_bytes: usize,
    pub snippet_max_chars: usize,
    pub max_file_bytes: u64,
}

impl Config {
    /// Creates a config with ecosystem-agnostic defaults: only VCS metadata
    /// directories (`.git`, `.hg`, `.svn`) are ignored. Add project-specific
    /// ignores with [`Config::with_ignored_dirs`] and [`Config::with_ignored_files`].
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Config {
            root: root.into(),
            ignored_dirs: [".git", ".hg", ".svn"]
                .into_iter()
                .map(str::to_string)
                .collect(),
            ignored_files: Vec::new(),
            max_read_lines: DEFAULT_MAX_READ_LINES,
            default_search_hits: DEFAULT_SEARCH_HITS,
            max_search_hits: MAX_SEARCH_HITS,
            hash_hex_bytes: DEFAULT_HASH_HEX_BYTES,
            snippet_max_chars: DEFAULT_SNIPPET_MAX_CHARS,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }

    pub fn with_ignored_dirs<I, S>(mut self, dirs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.ignored_dirs = dirs.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_ignored_files<I, S>(mut self, files: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.ignored_files = files.into_iter().map(Into::into).collect();
        self
    }

    pub fn ignore_dir(mut self, dir: impl Into<String>) -> Self {
        self.ignored_dirs.push(dir.into());
        self
    }

    pub fn ignore_file(mut self, file: impl Into<String>) -> Self {
        self.ignored_files.push(file.into());
        self
    }

    pub fn with_max_read_lines(mut self, max_read_lines: usize) -> Self {
        self.max_read_lines = max_read_lines;
        self
    }

    pub fn with_hash_hex_bytes(mut self, hash_hex_bytes: usize) -> Self {
        self.hash_hex_bytes = hash_hex_bytes;
        self
    }

    pub fn with_search_limits(mut self, default_hits: usize, max_hits: usize) -> Self {
        self.default_search_hits = default_hits;
        self.max_search_hits = max_hits;
        self
    }

    pub fn with_snippet_max_chars(mut self, snippet_max_chars: usize) -> Self {
        self.snippet_max_chars = snippet_max_chars;
        self
    }

    /// Files larger than this many bytes are skipped during scan/reindex.
    /// `0` means unlimited (the default).
    pub fn with_max_file_bytes(mut self, max_file_bytes: u64) -> Self {
        self.max_file_bytes = max_file_bytes;
        self
    }
}
