//! Cross-runtime `BroadcastChannel` fan-out over the process-wide named bus.
//!
//! Two real worker runtimes (each its own V8 isolate on its own OS thread) open
//! a channel with the same name; a post in one must arrive in the other and not
//! in the sender. The parent runtime boots both workers and never opens the
//! channel itself. This needs the full engine and the `rt-workers` extension, so
//! it lives here rather than in `rt-core`.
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
fn broadcast_fans_out_across_worker_runtimes() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-broadcast-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let name = format!("jsrex-bus-{}", std::process::id());
    let a_marker = dir.join("a-received.txt");
    let b_marker = dir.join("b-received.txt");
    let _ = std::fs::remove_file(&a_marker);
    let _ = std::fs::remove_file(&b_marker);

    let a_entry = dir.join("a.mjs");
    let b_entry = dir.join("b.mjs");
    let parent_entry = dir.join("parent.mjs");

    std::fs::write(
        &a_entry,
        format!(
            r#"
import {{ writeFile }} from 'rt:io'
const channel = new BroadcastChannel({name:?})
channel.onmessage = () => writeFile({a_marker:?}, 'A-received')
await new Promise((resolve) => setTimeout(resolve, 800))
channel.postMessage('hello')
await new Promise((resolve) => setTimeout(resolve, 1500))
channel.close()
"#,
            name = name,
            a_marker = a_marker.to_str().unwrap(),
        ),
    )
    .unwrap();

    std::fs::write(
        &b_entry,
        format!(
            r#"
import {{ writeFile }} from 'rt:io'
const channel = new BroadcastChannel({name:?})
channel.onmessage = (event) => writeFile({b_marker:?}, 'B-GOT:' + event.data)
await new Promise((resolve) => setTimeout(resolve, 2000))
channel.close()
"#,
            name = name,
            b_marker = b_marker.to_str().unwrap(),
        ),
    )
    .unwrap();

    std::fs::write(
        &parent_entry,
        format!(
            r#"
import {{ Worker }} from 'rt:workers'
new Worker({a:?})
new Worker({b:?})
await new Promise((resolve) => setTimeout(resolve, 4000))
"#,
            a = a_entry.to_str().unwrap(),
            b = b_entry.to_str().unwrap(),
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
    let mut received = None;
    while Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&b_marker) {
            received = Some(text);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let received = received.expect("worker B should receive the cross-runtime broadcast");
    assert_eq!(received, "B-GOT:hello");
    assert!(
        !a_marker.exists(),
        "the sender's runtime must not receive its own broadcast"
    );

    done_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the parent must shut its workers down (execution termination)");
    let _ = handle.join();
}
