//! `Worker.shutdown` must interrupt a running JS loop, not merely ask nicely.
//!
//! A worker whose module spins forever (`while (true) {}`) never lets its
//! `runtime.run` return on its own. `shutdown()` wires the parent's stop signal
//! to V8 execution termination, so the loop is cut short and the join completes.
#![cfg(feature = "engine-core")]

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rt_core::Runtime;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn shutdown_interrupts_a_spinning_worker() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-shutdown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let spin_entry = dir.join("spin.mjs");
    std::fs::write(&spin_entry, "while (true) {}\n").unwrap();

    let done_marker = dir.join("shutdown-done.txt");
    let _ = std::fs::remove_file(&done_marker);

    let parent_entry = dir.join("parent.mjs");
    std::fs::write(
        &parent_entry,
        format!(
            r#"
import {{ Worker }} from 'rt:workers'
import {{ writeFile }} from 'rt:io'
const worker = new Worker({spin:?})
await new Promise((resolve) => setTimeout(resolve, 1200))
const start = Date.now()
await worker.shutdown()
await writeFile({done:?}, 'shutdown:' + (Date.now() - start))
"#,
            spin = spin_entry.to_str().unwrap(),
            done = done_marker.to_str().unwrap(),
        ),
    )
    .unwrap();

    let (done_tx, done_rx) = mpsc::channel();
    let runtime_root = root.clone();
    let handle = std::thread::spawn(move || {
        let extension =
            rt_workers::engine::extension(rt_workers::engine::WorkerInner::parent(&runtime_root));
        let mut runtime = Runtime::with_extensions(&runtime_root, vec![extension])
            .expect("parent runtime with rt:workers");
        let result = runtime.run(parent_entry.to_str().unwrap());
        let _ = done_tx.send(());
        result
    });

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut marker = None;
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&done_marker) {
            marker = Some(text);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let marker = marker.expect("shutdown() must return; the spinning worker must be interrupted");
    assert!(
        marker.starts_with("shutdown:"),
        "unexpected shutdown marker: {marker}"
    );

    done_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the parent runtime must finish after shutting the worker down");
    let _ = handle.join();
}
