#![cfg(feature = "watch")]

use fileledger::engine::Runtime;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

#[test]
fn watcher_reindexes_external_create_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Arc::new(Runtime::new(dir.path()));
    runtime.scan();

    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let _guard = fileledger::watcher::watch(runtime.clone(), move |_rt, paths| {
        let _ = tx.lock().unwrap().send(paths.to_vec());
    })
    .unwrap();

    let path = dir.path().join("watched.txt");
    std::fs::write(&path, "hello\n").unwrap();
    let paths = rx.recv_timeout(Duration::from_secs(5)).expect("create event");
    assert!(paths.iter().any(|p| p.ends_with("watched.txt")));
    assert_eq!(runtime.stats().files, 1);

    std::fs::remove_file(&path).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.stats().files != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(runtime.stats().files, 0);
}
