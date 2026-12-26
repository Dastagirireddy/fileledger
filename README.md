# fileledger

[![crates.io](https://img.shields.io/crates/v/fileledger.svg)](https://crates.io/crates/fileledger)
[![docs.rs](https://docs.rs/fileledger/badge.svg)](https://docs.rs/fileledger)
[![CI](https://github.com/Dastagirireddy/fileledger/actions/workflows/ci.yml/badge.svg)](https://github.com/Dastagirireddy/fileledger/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Content-addressed file indexing, hashing, read tracking, search, and symbol outlines.

`fileledger` keeps a ledger of files keyed by path and content hash. It can scan a
directory, detect content changes, deduplicate repeated line reads per session,
search indexed text, and extract symbol outlines through a pluggable extractor
registry. Storage is injected through the `FileStore` trait.

## Features

- Hashing via a pluggable `Hasher` trait (Blake3 implementation included)
- Parallel file scanning with configurable ignored directories/files
- Incremental rescans that reuse records when size/mtime are unchanged
- Optional `max_file_bytes` cap to skip oversized files
- Per-session read-range tracking and duplicate-read stubs
- Safe relative-path reads, atomic patches, and writes
- Parallel substring search over text files with snippets and hit limits
- Pluggable symbol outline extraction (optional built-in JS/TS and Rust extractors)
- `os-store` feature (default) providing `OsFileStore` backed by the local filesystem
- `watch` feature providing a debounced filesystem watcher that reindexes changes

## Quick start

```rust
use fileledger::engine::Runtime;

let runtime = Runtime::new("/path/to/workspace");
let stats = runtime.scan();
println!("indexed {} files", stats.files);

let read = runtime.read_lines("session-1", "src/main.rs", 1, 20)?;
let hits = runtime.search("export", Some(10))?;
println!("{} hits", hits.hits.len());
```

## Ecosystem-agnostic defaults

`Config::new` ignores only VCS metadata directories (`.git`, `.hg`, `.svn`), and
`SymbolRegistry::new` starts empty. Opt into what you need:

```rust
use std::sync::Arc;
use fileledger::config::Config;
use fileledger::engine::Runtime;
use fileledger::symbols::SymbolRegistry;

let config = Config::new("/path/to/workspace")
    .with_ignored_dirs(["node_modules", "dist", "target"])
    .with_ignored_files(["package-lock.json", "Cargo.lock"]);

let runtime = Runtime::with_config(config)
    .with_symbols(SymbolRegistry::builtin());

// Or register extractors for other languages:
let mut symbols = SymbolRegistry::new();
// symbols.register(&["py"], Arc::new(MyPythonExtractor));
```

## Examples

Runnable examples live in [`examples/`](examples):

```bash
cargo run --example basic -- /path/to/workspace
cargo run --example in_memory
```

- `basic.rs` — scan a directory, list records, search, read lines, outline.
- `in_memory.rs` — implement a custom `FileStore` and run without touching disk.

For agent integrations, [`docs/agent-tools.json`](docs/agent-tools.json) contains
tool-schema definitions for the HTTP endpoints exposed by `workspace-runtime`
(scan, files, search, read_lines, outline, patch_file, write_file).

## API overview

### Modules

- `config` — `Config`, its constants, and builder methods.
- `hasher` — `Hasher` trait and `Blake3Hasher`.
- `store` — `FileStore` trait, `FileMeta`, and `OsFileStore` (feature `os-store`).
- `ledger` — `FileRecord`, `FileEntry`, `Stats`, and `Ledger`.
- `scanner` — `ScanStats` and `scan_workspace(store, hasher, config)`.
- `engine` — `Runtime`, operation traits, response/error types.
- `search` — `SearchHit`, `SearchResponse`, and `search_files(...)`.
- `symbols` — `SymbolSpan`, `SymbolExtractor`, built-in extractors, `SymbolRegistry`.
- `watcher` (feature `watch`) — `watch(runtime, on_change)` and `WatchGuard`.

### `Config`

```rust
use fileledger::config::Config;

let config = Config::new(".")                                  // root, VCS-only ignores
    .with_ignored_dirs(["node_modules", "target"])             // replace ignored_dirs
    .with_ignored_files(["package-lock.json", "Cargo.lock"])   // replace ignored_files
    .ignore_dir("vendor")                                      // append ignored dir
    .ignore_file("bun.lockb")                                  // append ignored file
    .with_max_read_lines(200)
    .with_hash_hex_bytes(8)
    .with_search_limits(50, 200)
    .with_snippet_max_chars(160)
    .with_max_file_bytes(16 * 1024 * 1024); // 0 = unlimited (default)
```

Public fields: `root`, `ignored_dirs`, `ignored_files`, `max_read_lines`,
`default_search_hits`, `max_search_hits`, `hash_hex_bytes`, `snippet_max_chars`,
`max_file_bytes`.

### `Runtime` (`engine`)

Constructors:

```rust
use std::sync::Arc;
use fileledger::config::Config;
use fileledger::engine::Runtime;
use fileledger::hasher::Blake3Hasher;
use fileledger::store::OsFileStore;
use fileledger::symbols::SymbolRegistry;

// Filesystem-backed, generic Config defaults, empty symbol registry:
let runtime = Runtime::new("/path/to/workspace");

// Custom config, still filesystem-backed:
let runtime = Runtime::with_config(Config::new("/path/to/workspace"));

// Custom storage + hasher:
let runtime = Runtime::with_parts(
    Config::new("/path/to/workspace"),
    Arc::new(OsFileStore),
    Arc::new(Blake3Hasher::new(8)),
);

// Opt into built-in JS/TS + Rust outline extraction:
let runtime = runtime.with_symbols(SymbolRegistry::builtin());
```

Operations:

- `scan() -> ScanStats` — full scan; replaces ledger records and clears sessions.
- `scan_with_previous(&HashMap<PathBuf, FileRecord>) -> ScanStats` — incremental
  scan that reuses records whose `mtime_ms`, `size` and hash length still match,
  avoiding re-reads/re-hashes.
- `records() -> HashMap<PathBuf, FileRecord>` — snapshot for persistence or a
  later incremental scan.
- `reset() -> ScanStats` — re-scan (same as `scan`).
- `reindex_paths(&[PathBuf]) -> usize` — apply create/modify/delete for specific
  paths; respects ignored dirs/files and `max_file_bytes`.
- `read_lines(session_id, rel, start, end) -> Result<ReadResponse, RuntimeError>`
  — 1-based inclusive lines; clamps to `max_read_lines`; returns
  `ReadResponse::Stub` when the same hash and range were already read in the session.
- `patch_file(session_id, rel, old_str, new_str) -> Result<PatchResponse, RuntimeError>`
  — unique-match replacement via atomic write.
- `write_file(session_id, rel, content) -> Result<WriteResponse, RuntimeError>`
  — atomic write, creating parent directories as needed.
- `outline(rel) -> Result<OutlineResponse, RuntimeError>` — symbol spans from the
  registered extractor for the file extension.
- `search(query, Option<usize>) -> Result<SearchResponse, RuntimeError>` — substring
  search over indexed paths with snippet extraction and hit cap.
- `stats() -> Stats` — `files`, `sessions`, `total_lines`.
- `files() -> Vec<FileEntry>` — indexed path, hash, size, line count, text flag,
  sorted by path.
- `config() -> &Config`, `root() -> &Path`.

Operation traits (`ReadOps`, `MutateOps`, `SearchOps`, `AdminOps`) are implemented
for `Runtime` and allow consumers to substitute a subset of capabilities. All
response types derive `Serialize`.

`RuntimeError` variants: `NotFound(String)`, `InvalidInput(String)`, `Io(io::Error)`.
Relative paths are validated; absolute paths and `..` escapes are rejected.

### `Hasher` and `FileStore`

```rust
use std::path::{Path, PathBuf};
use std::io;
use fileledger::hasher::Hasher;
use fileledger::store::{FileMeta, FileStore};

pub trait Hasher: Send + Sync {
    fn hash_hex(&self, bytes: &[u8]) -> String;
    fn hex_bytes(&self) -> usize;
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
```

`FileMeta` carries `mtime_ms` and `size`. `Blake3Hasher::new(hex_bytes)` clamps
`hex_bytes` to `1..=32` (2 hex chars per byte). `OsFileStore` implements atomic
writes via a temporary file plus rename.

### `Scanner` (`scanner`)

- `scan_workspace(store, hasher, config)` — parallel scan with no previous state.
- `scan_workspace_incremental(store, hasher, config, previous)` — parallel scan
  reusing matching previous `FileRecord`s. Work is distributed across
  `std::thread::available_parallelism()` threads (bounded by file count).

### `Ledger` (`ledger`)

- `FileRecord { hash, size, mtime_ms, line_count, is_text }` with
  `from_bytes(bytes, meta, hasher)`.
- `FileEntry { path, hash, size, line_count, is_text }`.
- `Stats { files, sessions, total_lines }`.
- `Ledger::replace(files)` — swap index and clear sessions.
- `Ledger::update(path, rec) -> bool` — insert/update; returns `true` when new or
  changed; clears that path's session read state on change.
- `Ledger::remove(path) -> bool` — remove file and its session state.
- `Ledger::claim_read(session_id, path, hash, start, end) -> Option<u32>` — records
  range and merges contiguous ranges; returns the first turn when already covered.
- `Ledger::files_sorted()`, `file_paths_sorted()`, `stats()`.

### `Symbols` (`symbols`)

- `SymbolSpan { kind, name, start_line, end_line }` (1-based inclusive lines).
- `SymbolExtractor` trait: `extract(&Path, &str) -> Vec<SymbolSpan>`.
- Built-in extractors: `JsTsExtractor` (routes, functions, classes, consts, types,
  imports), `RustExtractor` (functions, structs, enums, traits, impls, `use` imports),
  `NoopExtractor`.
- `extract_symbols(text)` — JavaScript/TypeScript convenience function.
- `SymbolRegistry`:
  - `new()` — empty registry, `NoopExtractor` fallback.
  - `builtin()` — registers JS/TS and Rust extractors.
  - `register(extensions, Arc<dyn SymbolExtractor>)` — map extensions to extractor.
  - `extractor_for(path)`, `extract(path, text)`.

### `Watcher` (`watcher`, feature `watch`)

```rust
use std::sync::Arc;
use fileledger::engine::Runtime;
use fileledger::watcher::watch;

let runtime = Arc::new(Runtime::new("/path/to/workspace"));
runtime.scan();
let _guard = watch(runtime.clone(), |runtime, changed_paths| {
    // Called after a debounced batch changed at least one record.
    println!("{} paths changed, {} files indexed", changed_paths.len(), runtime.stats().files);
})?;
```

- `watch(runtime, on_change) -> notify::Result<WatchGuard>` recursively watches
  `runtime.root()` with a 150 ms debounce, calls `reindex_paths` for
  create/modify/delete events, then invokes `on_change` if a batch changed the
  ledger.
- Keep the returned `WatchGuard` alive; dropping it stops watching.

```toml
[dependencies]
fileledger = { version = "1.1", features = ["watch"] }
```

### Response types

- `ReadResponse::Lines { path, hash, start, end, line_count, content }`
- `ReadResponse::Stub { path, hash, start, end, first_turn, message }`
- `PatchResponse { ok, path, new_hash, line_count, diff_lines }`
- `WriteResponse { ok, path, hash, line_count }`
- `OutlineResponse { path, hash, line_count, symbols }`
- `SearchResponse { query, hits, truncated }`, `SearchHit { path, line, snippet }`
- `ScanStats { files, text_files, total_lines, elapsed_ms }`

## Large workspaces

- Scanning and searching are parallelized across CPU cores.
- `scan_with_previous` plus `records()` lets consumers persist metadata and skip
  unchanged files on restart. The bundled `workspace-runtime` server persists a
  JSON cache (default `<root>/.fileledger-cache.json`, override with `CACHE_FILE`)
  and updates it after scan/watcher events.
- `max_file_bytes` skips oversized files before reading them.
- Search only scans records marked `is_text` (binary files are excluded).
- `read_lines` uses the stored `line_count` and streams to the requested range
  instead of collecting every line.
- Per-session read ranges are merged; consumers that create many sessions should
  recycle session IDs or call `reset()`/re-scan to clear session state.

## Feature flags

- `os-store` (default): enables `OsFileStore` and the `walkdir` dependency.
  Disable default features to use only custom `FileStore` implementations:

```toml
[dependencies]
fileledger = { version = "1.1", default-features = false }
```

- `watch`: enables `notify` and `fileledger::watcher::watch`:

```toml
[dependencies]
fileledger = { version = "1.1", features = ["watch"] }
```

Without `os-store`, construct runtimes with
`Runtime::with_parts(Config::new(root), store, hasher)`.

## Releasing

Version bumps are released automatically on pushes to `main`:

1. Update `version` in `Cargo.toml`.
2. Commit and push to `main`.

GitHub Actions runs the tests, publishes to crates.io (requires the
`CARGO_REGISTRY_TOKEN` repository secret), and creates the matching `vX.Y.Z` tag
and GitHub Release. If the tag already exists, the release job skips.

## License

MIT
