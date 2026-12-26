use std::fs;
use std::path::Path;
use fileledger::config::Config;
use fileledger::engine::{ReadResponse, Runtime, RuntimeError};
use fileledger::symbols::SymbolRegistry;

fn write(root: &Path, rel: &str, content: &str) {
    let p = root.join(rel);
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, content).unwrap();
}

fn component_src() -> String {
    let mut s = String::from(
        "import React from 'react';\nimport { useState } from 'react';\nimport { api } from '../api';\n\nexport function CheckoutForm({ items }) {\n",
    );
    for i in 0..80 {
        s.push_str(&format!("  const step{i} = items.length + {i};\n"));
    }
    s.push_str(
        "  return (\n    <form>\n      <button>Pay</button>\n    </form>\n  );\n}\n\nexport const HeroBanner = () => {\n  return <section>Hero</section>;\n};\n",
    );
    s
}

fn cart_src() -> &'static str {
    "import express from 'express';\nconst router = express.Router();\nrouter.get('/cart', (req, res) => {\n  res.json({ ok: true });\n});\nexport default router;\n"
}

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "src/components/CheckoutForm.tsx", &component_src());
    write(root, "src/routes/cart.ts", cart_src());
    write(root, "node_modules/pkg/index.js", "module.exports = 1;\n");
    write(root, "package-lock.json", "{}\n");
    write(root, ".next/cache/x.js", "junk\n");
    dir
}

fn test_config(root: &Path) -> Config {
    Config::new(root)
        .with_ignored_dirs(["node_modules", ".next"])
        .with_ignored_files(["package-lock.json"])
}

fn scanned(root: &Path) -> Runtime {
    let rt = Runtime::with_config(test_config(root)).with_symbols(SymbolRegistry::builtin());
    rt.scan();
    rt
}

fn lines(resp: &ReadResponse) -> (&str, usize, usize) {
    match resp {
        ReadResponse::Lines {
            hash,
            start,
            end,
            content,
            ..
        } => {
            assert!(!content.is_empty());
            (hash, *start, *end)
        }
        other => panic!("expected Lines, got {other:?}"),
    }
}

#[test]
fn scan_indexes_text_files_and_skips_noise() {
    let dir = fixture();
    let rt = Runtime::with_config(test_config(dir.path()));
    let stats = rt.scan();
    assert_eq!(stats.files, 2);
    assert_eq!(stats.text_files, 2);
    assert_eq!(stats.total_lines, 95 + 6);
    let s = rt.stats();
    assert_eq!(s.files, 2);
    assert_eq!(s.sessions, 0);
    assert_eq!(s.total_lines, 101);
}

#[test]
fn defaults_are_ecosystem_agnostic_and_extractors_are_opt_in() {
    let dir = fixture();
    let rt = Runtime::new(dir.path());
    let stats = rt.scan();
    assert_eq!(stats.files, 5);

    let out = rt.outline("src/routes/cart.ts").unwrap();
    assert!(out.symbols.is_empty());

    let builtin = Runtime::new(dir.path()).with_symbols(SymbolRegistry::builtin());
    let out = builtin.outline("src/routes/cart.ts").unwrap();
    assert!(out.symbols.iter().any(|s| s.name == "GET /cart"));
}

#[test]
fn repeated_reads_return_stub_within_session_but_not_across_sessions() {
    let dir = fixture();
    let rt = scanned(dir.path());
    let p = "src/components/CheckoutForm.tsx";

    let first = rt.read_lines("s1", p, 1, 10).unwrap();
    let (h1, start, end) = lines(&first);
    assert_eq!((start, end), (1, 10));
    assert_eq!(h1.len(), 16);
    assert!(h1.chars().all(|c| c.is_ascii_hexdigit()));

    let second = rt.read_lines("s1", p, 1, 10).unwrap();
    match second {
        ReadResponse::Stub {
            hash,
            first_turn,
            message,
            ..
        } => {
            assert_eq!(hash, h1);
            assert_eq!(first_turn, 1);
            assert!(message.contains("unchanged"));
        }
        other => panic!("expected Stub, got {other:?}"),
    }

    let subset = rt.read_lines("s1", p, 3, 8).unwrap();
    assert!(matches!(subset, ReadResponse::Stub { .. }));

    let fresh_session = rt.read_lines("s-other", p, 1, 10).unwrap();
    let (h_other, _, _) = lines(&fresh_session);
    assert_eq!(h_other, h1);

    let new_range = rt.read_lines("s1", p, 20, 30).unwrap();
    lines(&new_range);
}

#[test]
fn external_disk_change_invalidates_stub() {
    let dir = fixture();
    let rt = scanned(dir.path());
    let p = "src/components/CheckoutForm.tsx";

    let before = rt.read_lines("s1", p, 1, 10).unwrap();
    let (h1, _, _) = lines(&before);
    assert!(matches!(
        rt.read_lines("s1", p, 1, 10).unwrap(),
        ReadResponse::Stub { .. }
    ));

    let path = dir.path().join(p);
    let edited = fs::read_to_string(&path)
        .unwrap()
        .replace("const step2 = items.length + 2;", "const step2 = items.length + 555;");
    fs::write(&path, edited).unwrap();

    let after = rt.read_lines("s1", p, 1, 10).unwrap();
    match after {
        ReadResponse::Lines { hash, content, .. } => {
            assert_ne!(hash, h1);
            assert!(content.contains("555"));
        }
        other => panic!("expected fresh Lines after external edit, got {other:?}"),
    }
    assert!(matches!(
        rt.read_lines("s1", p, 1, 10).unwrap(),
        ReadResponse::Stub { .. }
    ));
}

#[test]
fn atomic_patch_updates_hash_invalidates_spans_and_leaves_other_files_alone() {
    let dir = fixture();
    let rt = scanned(dir.path());
    let p = "src/components/CheckoutForm.tsx";
    let cart = "src/routes/cart.ts";

    let comp_before = rt.read_lines("s1", p, 1, 95).unwrap();
    let (h1, _, _) = lines(&comp_before);
    let cart_before = rt.read_lines("s1", cart, 1, 6).unwrap();
    let (h_cart, _, _) = lines(&cart_before);
    assert!(matches!(
        rt.read_lines("s1", p, 1, 95).unwrap(),
        ReadResponse::Stub { .. }
    ));

    let old = "  const step10 = items.length + 10;";
    let new = "  const step10 = items.length + 999;";
    let patched = rt.patch_file("s1", p, old, new).unwrap();
    assert!(patched.ok);
    assert_ne!(patched.new_hash, h1);
    assert_eq!(patched.line_count, 95);
    assert_eq!(patched.diff_lines, 2);

    let disk = fs::read_to_string(dir.path().join(p)).unwrap();
    assert!(disk.contains(new));
    assert!(!disk.contains(old));

    let dir_entries: Vec<String> = fs::read_dir(dir.path().join("src/components"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        dir_entries.iter().all(|n| !n.contains(".tmp.")),
        "temp files left behind: {dir_entries:?}"
    );

    let after = rt.read_lines("s1", p, 1, 95).unwrap();
    match after {
        ReadResponse::Lines { hash, content, .. } => {
            assert_eq!(hash, patched.new_hash);
            assert!(content.contains("999"));
        }
        other => panic!("expected fresh Lines after patch, got {other:?}"),
    }
    assert!(matches!(
        rt.read_lines("s1", p, 1, 95).unwrap(),
        ReadResponse::Stub { .. }
    ));

    let cart_after = rt.read_lines("s1", cart, 1, 6).unwrap();
    match cart_after {
        ReadResponse::Stub { hash, .. } => assert_eq!(hash, h_cart),
        other => panic!("cart should be unchanged stub, got {other:?}"),
    }
}

#[test]
fn patch_rejects_missing_or_ambiguous_matches_without_touching_disk() {
    let dir = fixture();
    let rt = scanned(dir.path());
    let p = "src/components/CheckoutForm.tsx";
    let original = fs::read_to_string(dir.path().join(p)).unwrap();

    let missing = rt.patch_file("s1", p, "this text is not present", "x");
    assert!(matches!(missing, Err(RuntimeError::InvalidInput(_))));

    let ambiguous = rt.patch_file("s1", p, "items", "products");
    match ambiguous {
        Err(RuntimeError::InvalidInput(m)) => assert!(m.contains("must be unique")),
        other => panic!("expected ambiguity error, got {other:?}"),
    }

    let empty = rt.patch_file("s1", p, "", "x");
    assert!(matches!(empty, Err(RuntimeError::InvalidInput(_))));

    assert_eq!(fs::read_to_string(dir.path().join(p)).unwrap(), original);
}

#[test]
fn read_lines_clamps_to_200_lines_and_tracks_merged_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let mut src = String::new();
    for i in 1..=300 {
        src.push_str(&format!("line {i}\n"));
    }
    write(dir.path(), "big.txt", &src);
    let rt = scanned(dir.path());

    let first = rt.read_lines("s1", "big.txt", 1, 500).unwrap();
    match &first {
        ReadResponse::Lines {
            start,
            end,
            line_count,
            content,
            ..
        } => {
            assert_eq!((*start, *end), (1, 200));
            assert_eq!(*line_count, 300);
            assert_eq!(content.lines().count(), 200);
            assert!(content.lines().next().unwrap().trim_start().starts_with("1:"));
            assert!(content.lines().last().unwrap().trim_start().starts_with("200:"));
        }
        other => panic!("expected Lines, got {other:?}"),
    }

    assert!(matches!(
        rt.read_lines("s1", "big.txt", 100, 150).unwrap(),
        ReadResponse::Stub { .. }
    ));

    let second = rt.read_lines("s1", "big.txt", 150, 250).unwrap();
    match &second {
        ReadResponse::Lines { start, end, .. } => assert_eq!((*start, *end), (150, 250)),
        other => panic!("expected Lines, got {other:?}"),
    }

    assert!(matches!(
        rt.read_lines("s1", "big.txt", 1, 200).unwrap(),
        ReadResponse::Stub { .. }
    ));

    let err = rt.read_lines("s1", "big.txt", 400, 410);
    assert!(matches!(err, Err(RuntimeError::InvalidInput(_))));

    let some = rt.read_lines("s1", "big.txt", 250, 260).unwrap();
    lines(&some);
}

#[test]
fn path_traversal_and_absolute_paths_are_rejected() {
    let dir = fixture();
    let rt = scanned(dir.path());
    for bad in ["../secret.txt", "/etc/passwd", "src/../../x", ""] {
        let res = rt.read_lines("s1", bad, 1, 5);
        assert!(
            matches!(res, Err(RuntimeError::InvalidInput(_))),
            "{bad} should be rejected, got {res:?}"
        );
    }
    let missing = rt.read_lines("s1", "src/nope.ts", 1, 5);
    assert!(matches!(missing, Err(RuntimeError::NotFound(_))));
}

#[test]
fn outline_returns_spans_and_read_lines_fetches_only_that_span() {
    let dir = fixture();
    let rt = scanned(dir.path());
    let p = "src/components/CheckoutForm.tsx";

    let outline = rt.outline(p).unwrap();
    assert_eq!(outline.line_count, 95);
    let find = |name: &str| outline.symbols.iter().find(|s| s.name == name).unwrap().clone();

    let imports = find("imports");
    assert_eq!((imports.kind.as_str(), imports.start_line, imports.end_line), ("imports", 1, 3));
    let form = find("CheckoutForm");
    assert_eq!((form.kind.as_str(), form.start_line, form.end_line), ("function", 5, 91));
    let hero = find("HeroBanner");
    assert_eq!((hero.kind.as_str(), hero.start_line, hero.end_line), ("const", 93, 95));

    let slice = rt.read_lines("s1", p, hero.start_line, hero.end_line).unwrap();
    match slice {
        ReadResponse::Lines { content, .. } => {
            let text_lines: Vec<&str> = content.lines().collect();
            assert_eq!(text_lines.len(), 3);
            assert!(text_lines[0].contains("HeroBanner"));
            assert!(text_lines[2].trim_end().ends_with("};"));
        }
        other => panic!("expected Lines, got {other:?}"),
    }

    let cart = rt.outline("src/routes/cart.ts").unwrap();
    let route = cart.symbols.iter().find(|s| s.kind == "route").unwrap();
    assert_eq!(route.name, "GET /cart");
    assert_eq!((route.start_line, route.end_line), (3, 5));
}

#[test]
fn search_returns_path_line_snippets_and_caps_hits() {
    let dir = fixture();
    let rt = scanned(dir.path());

    let one = rt.search("HeroBanner", None).unwrap();
    assert_eq!(one.hits.len(), 1);
    assert_eq!(one.hits[0].path, "src/components/CheckoutForm.tsx");
    assert_eq!(one.hits[0].line, 93);
    assert!(one.hits[0].snippet.contains("export const HeroBanner"));
    assert!(!one.truncated);

    let route = rt.search("router.get", None).unwrap();
    assert_eq!(route.hits.len(), 1);
    assert_eq!(route.hits[0].path, "src/routes/cart.ts");
    assert_eq!(route.hits[0].line, 3);

    let many = rt.search("items", Some(5)).unwrap();
    assert_eq!(many.hits.len(), 5);
    assert!(many.truncated);
    let sorted_lines: Vec<usize> = many.hits.iter().map(|h| h.line).collect();
    let mut expected = sorted_lines.clone();
    expected.sort();
    assert_eq!(sorted_lines, expected);

    let none = rt.search("zzz_not_there", None).unwrap();
    assert!(none.hits.is_empty());
    assert!(!none.truncated);

    assert!(matches!(rt.search("", None), Err(RuntimeError::InvalidInput(_))));
}

#[test]
fn write_file_creates_new_files_and_invalidates_previous_reads() {
    let dir = fixture();
    let rt = scanned(dir.path());
    let p = "src/app/new/page.ts";

    let w = rt.write_file("s1", p, "export const A = 1;\nexport const B = 2;\n").unwrap();
    assert!(w.ok);
    assert_eq!(w.line_count, 2);
    assert_eq!(rt.stats().files, 3);
    assert!(dir.path().join(p).exists());

    let read = rt.read_lines("s1", p, 1, 10).unwrap();
    let (h1, _, _) = lines(&read);
    assert_eq!(h1, w.hash);

    let w2 = rt.write_file("s1", p, "export const A = 1;\nexport const B = 3;\n").unwrap();
    assert_ne!(w2.hash, w.hash);
    let read2 = rt.read_lines("s1", p, 1, 10).unwrap();
    match read2 {
        ReadResponse::Lines { hash, content, .. } => {
            assert_eq!(hash, w2.hash);
            assert!(content.contains("B = 3"));
        }
        other => panic!("expected fresh Lines after write, got {other:?}"),
    }
}

#[test]
fn binary_files_are_indexed_but_not_read_as_text() {
    let dir = fixture();
    let rt = Runtime::with_config(test_config(dir.path()));
    fs::write(dir.path().join("src/blob.bin"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
    let stats = rt.scan();
    assert_eq!(stats.files, 3);
    assert_eq!(stats.text_files, 2);

    let read = rt.read_lines("s1", "src/blob.bin", 1, 10);
    assert!(matches!(read, Err(RuntimeError::InvalidInput(_))));
    let outline = rt.outline("src/blob.bin");
    assert!(matches!(outline, Err(RuntimeError::InvalidInput(_))));
    let search = rt.search("abc", None).unwrap();
    assert!(search.hits.is_empty());
}

#[test]
fn hashes_are_stable_across_runtime_instances_and_reset_clears_sessions() {
    let dir = fixture();
    let rt1 = scanned(dir.path());
    let rt2 = scanned(dir.path());
    let a = rt1.read_lines("s1", "src/routes/cart.ts", 1, 6).unwrap();
    let b = rt2.read_lines("s2", "src/routes/cart.ts", 1, 6).unwrap();
    assert_eq!(lines(&a).0, lines(&b).0);

    assert_eq!(rt1.stats().sessions, 1);
    let reset = rt1.reset();
    assert_eq!(reset.files, 2);
    assert_eq!(rt1.stats().sessions, 0);
    let fresh = rt1.read_lines("s1", "src/routes/cart.ts", 1, 6).unwrap();
    assert!(matches!(fresh, ReadResponse::Lines { .. }));
}

struct FailingWriteStore;

impl fileledger::store::FileStore for FailingWriteStore {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        fileledger::store::OsFileStore.read(path)
    }
    fn write_atomic(&self, _path: &Path, _bytes: &[u8]) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "simulated write failure",
        ))
    }
    fn meta(&self, path: &Path) -> std::io::Result<fileledger::store::FileMeta> {
        fileledger::store::OsFileStore.meta(path)
    }
    fn list_files(
        &self,
        root: &Path,
        ignored_dirs: &[String],
        ignored_files: &[String],
    ) -> Vec<std::path::PathBuf> {
        fileledger::store::OsFileStore.list_files(root, ignored_dirs, ignored_files)
    }
}

#[test]
fn injected_store_failure_proves_atomicity_and_dip() {
    use std::sync::Arc;
    use fileledger::config::Config;
    use fileledger::hasher::Blake3Hasher;

    let dir = fixture();
    let rt = Runtime::with_parts(
        Config::new(dir.path()),
        Arc::new(FailingWriteStore),
        Arc::new(Blake3Hasher::new(8)),
    );
    rt.scan();
    let p = "src/components/CheckoutForm.tsx";
    let original = fs::read_to_string(dir.path().join(p)).unwrap();
    let initial = rt.read_lines("s1", p, 1, 5).unwrap();
    let h = lines(&initial).0.to_string();

    let res = rt.patch_file("s1", p, "  const step3 = items.length + 3;", "  const step3 = 0;");
    assert!(matches!(res, Err(RuntimeError::Io(_))));

    assert_eq!(fs::read_to_string(dir.path().join(p)).unwrap(), original);
    match rt.read_lines("s1", p, 1, 5).unwrap() {
        ReadResponse::Stub { hash, .. } => assert_eq!(hash, h),
        other => panic!("ledger must not invalidate when write fails, got {other:?}"),
    }
}

#[test]
fn injected_config_changes_read_cap_and_hash_length() {
    use std::sync::Arc;
    use fileledger::config::Config;
    use fileledger::hasher::Blake3Hasher;

    let dir = fixture();
    let mut cfg = Config::new(dir.path());
    cfg.max_read_lines = 5;
    cfg.hash_hex_bytes = 4;
    let rt = Runtime::with_parts(
        cfg,
        Arc::new(fileledger::store::OsFileStore),
        Arc::new(Blake3Hasher::new(4)),
    );
    rt.scan();
    let p = "src/components/CheckoutForm.tsx";

    let first = rt.read_lines("s1", p, 1, 100).unwrap();
    match &first {
        ReadResponse::Lines {
            hash,
            start,
            end,
            content,
            ..
        } => {
            assert_eq!(hash.len(), 8);
            assert_eq!((*start, *end), (1, 5));
            assert_eq!(content.lines().count(), 5);
        }
        other => panic!("expected Lines, got {other:?}"),
    }
    assert!(matches!(
        rt.read_lines("s1", p, 1, 5).unwrap(),
        ReadResponse::Stub { .. }
    ));
    lines(&rt.read_lines("s1", p, 6, 10).unwrap());
}

#[test]
fn rust_outline_uses_extension_specific_extractor() {
    let dir = fixture();
    write(
        dir.path(),
        "src/lib.rs",
        "use std::fs;\nuse std::io;\n\npub struct Widget {\n    pub name: String,\n}\n\nimpl Widget {\n    pub fn new() -> Self {\n        Self { name: String::new() }\n    }\n}\n\npub fn helper(x: u32) -> u32 {\n    x + 1\n}\n",
    );
    write(dir.path(), "README.md", "# title\n\nsome text\n");
    let rt = scanned(dir.path());

    let out = rt.outline("src/lib.rs").unwrap();
    let pairs: Vec<(&str, &str, usize, usize)> = out
        .symbols
        .iter()
        .map(|s| (s.kind.as_str(), s.name.as_str(), s.start_line, s.end_line))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("imports", "imports", 1, 2),
            ("struct", "Widget", 4, 6),
            ("impl", "Widget", 8, 12),
            ("function", "new", 9, 11),
            ("function", "helper", 14, 16),
        ]
    );

    let md = rt.outline("README.md").unwrap();
    assert!(md.symbols.is_empty());

    let ts = rt.outline("src/components/CheckoutForm.tsx").unwrap();
    assert!(ts.symbols.iter().any(|s| s.name == "CheckoutForm"));
    assert!(!ts.symbols.iter().any(|s| s.name == "helper"));
}

struct MagicExtractor;

impl fileledger::symbols::SymbolExtractor for MagicExtractor {
    fn extract(
        &self,
        _path: &Path,
        text: &str,
    ) -> Vec<fileledger::symbols::SymbolSpan> {
        vec![fileledger::symbols::SymbolSpan {
            kind: "magic".into(),
            name: format!("{} lines", text.lines().count()),
            start_line: 1,
            end_line: text.lines().count(),
        }]
    }
}

#[test]
fn custom_symbol_extractor_can_be_registered_for_new_extension() {
    use std::sync::Arc;
    use fileledger::symbols::SymbolRegistry;

    let dir = fixture();
    write(dir.path(), "config.magic", "alpha\nbeta\ngamma\n");
    let mut registry = SymbolRegistry::new();
    assert!(registry.extractor_for(Path::new("x.ts")).extract(Path::new("x.ts"), "const a = 1;").is_empty());
    registry.register(&["magic"], Arc::new(MagicExtractor));

    let rt = Runtime::new(dir.path()).with_symbols(registry);
    let out = rt.outline("config.magic").unwrap();
    assert_eq!(out.symbols.len(), 1);
    assert_eq!(out.symbols[0].kind, "magic");
    assert_eq!(out.symbols[0].name, "3 lines");
    assert_eq!((out.symbols[0].start_line, out.symbols[0].end_line), (1, 3));
}

#[test]
fn incremental_scan_reuses_unchanged_records_without_reading() {
    use fileledger::config::Config;
    use fileledger::hasher::Blake3Hasher;
    use fileledger::store::{FileMeta, FileStore, OsFileStore};
    use std::io;
    use std::path::PathBuf;
    use std::sync::Arc;

    struct NoReadStore;

    impl FileStore for NoReadStore {
        fn read(&self, _path: &Path) -> io::Result<Vec<u8>> {
            Err(io::Error::new(io::ErrorKind::Other, "read not expected"))
        }
        fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            OsFileStore.write_atomic(path, bytes)
        }
        fn meta(&self, path: &Path) -> io::Result<FileMeta> {
            OsFileStore.meta(path)
        }
        fn list_files(
            &self,
            root: &Path,
            ignored_dirs: &[String],
            ignored_files: &[String],
        ) -> Vec<PathBuf> {
            OsFileStore.list_files(root, ignored_dirs, ignored_files)
        }
    }

    let dir = fixture();
    let rt = Runtime::with_config(test_config(dir.path()));
    rt.scan();
    let previous = rt.records();
    assert_eq!(previous.len(), 2);

    let cached = Runtime::with_parts(
        Config::new(dir.path())
            .with_ignored_dirs(["node_modules", ".next"])
            .with_ignored_files(["package-lock.json"]),
        Arc::new(NoReadStore),
        Arc::new(Blake3Hasher::new(8)),
    );
    let stats = cached.scan_with_previous(&previous);
    assert_eq!(stats.files, 2);
    assert_eq!(stats.total_lines, 101);
    assert_eq!(cached.stats().files, 2);
}

#[test]
fn max_file_bytes_skips_oversized_files() {
    let dir = fixture();
    write(dir.path(), "src/small.txt", "hi\n");
    let rt = Runtime::with_config(test_config(dir.path()).with_max_file_bytes(16));
    let stats = rt.scan();
    assert_eq!(stats.files, 1);
    assert_eq!(stats.total_lines, 1);
    let files = rt.files();
    assert_eq!(files[0].path, "src/small.txt");
}
