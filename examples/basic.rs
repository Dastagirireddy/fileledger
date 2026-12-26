use fileledger::config::Config;
use fileledger::engine::{ReadResponse, Runtime};
use fileledger::symbols::SymbolRegistry;
use std::env;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = env::args().nth(1).unwrap_or_else(|| ".".to_string());
    let config = Config::new(&root)
        .with_ignored_dirs(["target", "node_modules", ".git"])
        .with_ignored_files(["Cargo.lock", "package-lock.json"]);
    let runtime = Runtime::with_config(config).with_symbols(SymbolRegistry::builtin());

    let stats = runtime.scan();
    println!(
        "indexed {} files ({} text, {} lines) in {} ms",
        stats.files, stats.text_files, stats.total_lines, stats.elapsed_ms
    );

    for file in runtime.files().into_iter().take(5) {
        println!("  {}  {} ({} lines)", file.hash, file.path, file.line_count);
    }

    let hits = runtime.search("fileledger", Some(5))?;
    println!("search hits: {}", hits.hits.len());
    for hit in hits.hits {
        println!("  {}:{} {}", hit.path, hit.line, hit.snippet);
    }

    if let Some(file) = runtime.files().into_iter().find(|f| f.is_text) {
        let response = runtime.read_lines("example-session", &file.path, 1, 10)?;
        let hash = match &response {
            ReadResponse::Lines { hash, .. } | ReadResponse::Stub { hash, .. } => hash,
        };
        println!("read {} (hash {})", file.path, hash);
        if let Ok(outline) = runtime.outline(&file.path) {
            println!("outline symbols: {}", outline.symbols.len());
        }
    }

    Ok(())
}
