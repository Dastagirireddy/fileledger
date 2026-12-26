//! Content-addressed file ledger: indexing, hashing, read tracking, search, and outlines.
//!
//! `fileledger` tracks workspace files by path and content hash, reports changes,
//! deduplicates repeated line reads per session, searches indexed text, and extracts
//! symbol outlines. Filesystem access is abstracted behind the [`store::FileStore`]
//! trait so the core can run against any storage backend.
//!
//! Scanning and search use multiple threads via `std::thread::scope`. For large
//! workspaces, [`engine::Runtime::scan_with_previous`] reuses records whose size,
//! mtime and hash length are unchanged, and [`config::Config::max_file_bytes`]
//! can cap file sizes that are read and hashed.
//!
//! # Quick start
//!
//! ```no_run
//! use fileledger::engine::Runtime;
//!
//! let runtime = Runtime::new("/path/to/workspace");
//! let stats = runtime.scan();
//! println!("indexed {} files", stats.files);
//! ```
//!
//! # Ecosystem-agnostic defaults
//!
//! [`config::Config::new`] ignores only VCS metadata directories (`.git`, `.hg`,
//! `.svn`) and [`symbols::SymbolRegistry::new`] starts empty. Project-specific
//! ignore rules are added with [`config::Config::with_ignored_dirs`] /
//! [`config::Config::with_ignored_files`], and the built-in JavaScript/TypeScript
//! and Rust extractors are opt-in via [`symbols::SymbolRegistry::builtin`].
//!
//! # Features
//!
//! - `os-store` (default): enables [`store::OsFileStore`], backed by the local
//!   filesystem and `walkdir`. Disable default features to use only in-memory or
//!   custom [`store::FileStore`] implementations.
//! - `watch`: enables `watcher::watch`, a debounced filesystem watcher that
//!   applies changes through [`engine::Runtime::reindex_paths`]. Requires `notify`.

pub mod config;
pub mod engine;
pub mod hasher;
pub mod ledger;
pub mod scanner;
pub mod search;
pub mod store;
pub mod symbols;
#[cfg(feature = "watch")]
pub mod watcher;
