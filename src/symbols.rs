use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SymbolSpan {
    pub kind: String,
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
}

pub trait SymbolExtractor: Send + Sync {
    fn extract(&self, path: &Path, text: &str) -> Vec<SymbolSpan>;
}

static ROUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\s*\w+\.(get|post|put|patch|delete|all)\(\s*['"]([^'"]+)['"]"#).unwrap()
});
static FN_EXPORT_DEFAULT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*export\s+default\s+(?:async\s+)?function\s+(\w+)").unwrap());
static FN_EXPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*export\s+(?:async\s+)?function\s+(\w+)").unwrap());
static FN_PLAIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:async\s+)?function\s+(\w+)").unwrap());
static CLASS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+(?:default\s+)?)?(?:abstract\s+)?class\s+(\w+)").unwrap()
});
static CONST_ARROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:const|let|var)\s+(\w+)\s*(?::[^=]+)?=\s*(?:async\s*)?(?:\([^)]*\)|\w+)\s*=>")
        .unwrap()
});
static CONST_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:const|let|var)\s+(\w+)\s*(?::[^=]+)?=\s*(?:async\s+)?function\b")
        .unwrap()
});
static TYPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:export\s+)?(?:interface|type)\s+(\w+)").unwrap()
});

static RS_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+(\w+)").unwrap()
});
static RS_STRUCT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?struct\s+(\w+)").unwrap()
});
static RS_ENUM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?enum\s+(\w+)").unwrap()
});
static RS_TRAIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?trait\s+(\w+)").unwrap()
});
static RS_IMPL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:unsafe\s+)?impl(?:<[^>]*>)?\s+(?:[\w:<>]+\s+for\s+)?(\w+)").unwrap()
});

fn is_import(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("import ")
        || t.starts_with("import{")
        || t.starts_with("import'")
        || t.starts_with("import\"")
        || t.starts_with("export * from")
        || t.starts_with("export {")
        || (t.starts_with("export ") && t.contains(" from "))
}

fn is_rust_use(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("use ") || t.starts_with("pub use ")
}

fn find_block_end(lines: &[&str], start: usize) -> usize {
    let first = lines[start];
    let mut open: Option<(usize, usize)> = None;
    if let Some(pos) = first.rfind('{') {
        open = Some((start, pos));
    } else {
        let trimmed = first.trim_end();
        let continues = trimmed.ends_with('=') || trimmed.ends_with("=>") || trimmed.ends_with(',');
        let mut look = start + 1;
        while continues && look < lines.len() && look <= start + 5 {
            let l = lines[look];
            if l.contains(';') && !l.contains('{') {
                break;
            }
            if let Some(pos) = l.rfind('{') {
                open = Some((look, pos));
                break;
            }
            look += 1;
        }
    }
    let Some((ol, opos)) = open else {
        return start;
    };
    let mut depth = 0i32;
    for (li, line) in lines.iter().enumerate().skip(ol) {
        let slice = if li == ol { &line[opos..] } else { line };
        for ch in slice.chars() {
            if ch == '{' {
                depth += 1;
            } else if ch == '}' && depth > 0 {
                depth -= 1;
                if depth == 0 {
                    return li;
                }
            }
        }
    }
    lines.len().saturating_sub(1)
}

fn extract_with(
    lines: &[&str],
    is_group_line: impl Fn(&str) -> bool,
    match_item: impl Fn(&str) -> Option<(&'static str, String)>,
) -> Vec<SymbolSpan> {
    let mut spans: Vec<SymbolSpan> = Vec::new();

    let mut i = 0;
    while i < lines.len() {
        if is_group_line(lines[i]) {
            let start = i;
            let mut end = i;
            while end + 1 < lines.len() && is_group_line(lines[end + 1]) {
                end += 1;
            }
            spans.push(SymbolSpan {
                kind: "imports".into(),
                name: "imports".into(),
                start_line: start + 1,
                end_line: end + 1,
            });
            i = end + 1;
        } else {
            i += 1;
        }
    }

    let mut idx = 0;
    while idx < lines.len() {
        let line = lines[idx];
        if is_group_line(line) {
            idx += 1;
            continue;
        }
        if let Some((kind, name)) = match_item(line) {
            let end = find_block_end(lines, idx);
            spans.push(SymbolSpan {
                kind: kind.to_string(),
                name,
                start_line: idx + 1,
                end_line: end + 1,
            });
            if kind == "impl" {
                idx += 1;
            } else {
                idx = end + 1;
            }
        } else {
            idx += 1;
        }
    }

    spans.sort_by_key(|s| s.start_line);
    spans
}

fn match_js(line: &str) -> Option<(&'static str, String)> {
    if let Some(c) = ROUTE_RE.captures(line) {
        return Some(("route", format!("{} {}", c[1].to_uppercase(), &c[2])));
    }
    if let Some(c) = FN_EXPORT_DEFAULT.captures(line) {
        return Some(("function", c[1].to_string()));
    }
    if let Some(c) = FN_EXPORT.captures(line) {
        return Some(("function", c[1].to_string()));
    }
    if let Some(c) = FN_PLAIN.captures(line) {
        return Some(("function", c[1].to_string()));
    }
    if let Some(c) = CLASS_RE.captures(line) {
        return Some(("class", c[1].to_string()));
    }
    if let Some(c) = CONST_ARROW.captures(line) {
        return Some(("const", c[1].to_string()));
    }
    if let Some(c) = CONST_FN.captures(line) {
        return Some(("const", c[1].to_string()));
    }
    if let Some(c) = TYPE_RE.captures(line) {
        return Some(("type", c[1].to_string()));
    }
    None
}

fn match_rust(line: &str) -> Option<(&'static str, String)> {
    if let Some(c) = RS_FN.captures(line) {
        return Some(("function", c[1].to_string()));
    }
    if let Some(c) = RS_STRUCT.captures(line) {
        return Some(("struct", c[1].to_string()));
    }
    if let Some(c) = RS_ENUM.captures(line) {
        return Some(("enum", c[1].to_string()));
    }
    if let Some(c) = RS_TRAIT.captures(line) {
        return Some(("trait", c[1].to_string()));
    }
    if let Some(c) = RS_IMPL.captures(line) {
        return Some(("impl", c[1].to_string()));
    }
    None
}

pub fn extract_symbols(text: &str) -> Vec<SymbolSpan> {
    let lines: Vec<&str> = text.lines().collect();
    extract_with(&lines, is_import, match_js)
}

pub struct JsTsExtractor;

impl SymbolExtractor for JsTsExtractor {
    fn extract(&self, _path: &Path, text: &str) -> Vec<SymbolSpan> {
        extract_symbols(text)
    }
}

pub struct RustExtractor;

impl SymbolExtractor for RustExtractor {
    fn extract(&self, _path: &Path, text: &str) -> Vec<SymbolSpan> {
        let lines: Vec<&str> = text.lines().collect();
        extract_with(&lines, is_rust_use, match_rust)
    }
}

pub struct NoopExtractor;

impl SymbolExtractor for NoopExtractor {
    fn extract(&self, _path: &Path, _text: &str) -> Vec<SymbolSpan> {
        Vec::new()
    }
}

pub struct SymbolRegistry {
    by_ext: HashMap<String, Arc<dyn SymbolExtractor>>,
    fallback: Arc<dyn SymbolExtractor>,
}

impl Default for SymbolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SymbolRegistry {
    /// Creates an empty registry: no symbols are extracted until extractors are
    /// registered with [`SymbolRegistry::register`].
    pub fn new() -> Self {
        SymbolRegistry {
            by_ext: HashMap::new(),
            fallback: Arc::new(NoopExtractor),
        }
    }

    /// Creates a registry with the built-in JavaScript/TypeScript and Rust
    /// extractors registered. Other languages can be added via
    /// [`SymbolRegistry::register`].
    pub fn builtin() -> Self {
        let mut reg = SymbolRegistry::new();
        reg.register(
            &["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts"],
            Arc::new(JsTsExtractor),
        );
        reg.register(&["rs"], Arc::new(RustExtractor));
        reg
    }

    pub fn register(&mut self, extensions: &[&str], extractor: Arc<dyn SymbolExtractor>) {
        for ext in extensions {
            self.by_ext.insert(ext.to_ascii_lowercase(), extractor.clone());
        }
    }

    pub fn extractor_for(&self, path: &Path) -> &dyn SymbolExtractor {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        match ext.and_then(|e| self.by_ext.get(&e)) {
            Some(ex) => ex.as_ref(),
            None => self.fallback.as_ref(),
        }
    }

    pub fn extract(&self, path: &Path, text: &str) -> Vec<SymbolSpan> {
        self.extractor_for(path).extract(path, text)
    }
}
