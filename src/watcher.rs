use crate::engine::Runtime;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher, recommended_watcher};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(150);

pub struct WatchGuard {
    _watcher: RecommendedWatcher,
    _handle: thread::JoinHandle<()>,
}

fn is_relevant(kind: &EventKind) -> bool {
    !matches!(kind, EventKind::Access(_))
}

fn collect(result: notify::Result<Event>, paths: &mut BTreeSet<PathBuf>) {
    match result {
        Ok(event) => {
            if is_relevant(&event.kind) {
                paths.extend(event.paths);
            }
        }
        Err(e) => eprintln!("watch error: {e}"),
    }
}

/// Watches `runtime.root()` recursively and applies debounced create/modify/delete
/// changes via [`Runtime::reindex_paths`]. `on_change` runs after a batch changes
/// at least one ledger record (for example, to persist a cache).
///
/// The returned [`WatchGuard`] must be kept alive for watching to continue.
pub fn watch<F>(runtime: Arc<Runtime>, on_change: F) -> notify::Result<WatchGuard>
where
    F: Fn(&Runtime, &[PathBuf]) + Send + 'static,
{
    let root = runtime.root().to_path_buf();
    let (tx, rx) = channel::<notify::Result<Event>>();
    let mut watcher = recommended_watcher(move |res| {
        let _ = tx.send(res);
    })?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    let handle = thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            let mut paths = BTreeSet::new();
            collect(first, &mut paths);
            loop {
                match rx.recv_timeout(DEBOUNCE) {
                    Ok(res) => collect(res, &mut paths),
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            if paths.is_empty() {
                continue;
            }
            let changed: Vec<PathBuf> = paths.into_iter().collect();
            if runtime.reindex_paths(&changed) > 0 {
                on_change(&runtime, &changed);
            }
        }
    });
    Ok(WatchGuard {
        _watcher: watcher,
        _handle: handle,
    })
}
