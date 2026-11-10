//! Engine-gated smoke for `serve({ threads: N })` and explicit socket handoff.
//!
//! `threads: N` spawns `N` `Worker`s of the same module (each a shared-nothing
//! jsrex runtime on its own OS thread) and fans accepts across a native acceptor
//! pool; `server.passConnection(connId, channel)` pushes a live socket from a
//! handler into a `Worker` that adopts it. Both need the full runtime plus the
//! `rt-workers` extension, so they live here rather than in `rt-core`.
#![cfg(feature = "engine-core")]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rt_core::Runtime;

mod common;

use common::free_port;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn parent_runtime(root: &Path) -> Runtime {
    let extension = rt_workers::engine::extension(rt_workers::engine::WorkerInner::parent(root));
    Runtime::with_extensions(root, vec![extension]).expect("build a runtime with rt:workers")
}

fn wait_for_port(port: u16, deadline: Duration) {
    let start = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        if start.elapsed() > deadline {
            panic!("server on port {port} never came up");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn http_get(port: u16, path: &str) -> String {
    let start = Instant::now();
    loop {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .write_all(
                    format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                )
                .unwrap();
            let mut buf = String::new();
            let _ = stream.read_to_string(&mut buf);
            return buf;
        }
        if start.elapsed() > Duration::from_secs(4) {
            panic!("client connect failed");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn spawn_runtime(root: PathBuf, entry: PathBuf) {
    std::thread::spawn(move || {
        let mut rt = parent_runtime(&root);
        if let Err(error) = rt.run_auto(entry.to_str().unwrap()) {
            eprintln!("runtime ended: {error}");
        }
    });
}

/// `serve({ threads: 2 })` runs the module in two worker runtimes, so requests
/// are answered by more than one runtime. The module claims a process-global id
/// on boot (parent 0, workers 1 and 2) and answers with it; the client must see
/// at least two distinct worker ids.
#[test]
fn threads_run_n_handler_runtimes() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-workers-threads");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("threads.mjs");
    let port = free_port();
    let key = format!("jsrex-threads-{port}-{}", std::process::id());

    let source = format!(
        r#"
import {{ serve, Response }} from 'rt:net';
import {{ shareBuffer, openSharedBuffer }} from 'rt:workers';

const KEY = {key:?};
let shared;
try {{ shared = openSharedBuffer(KEY); }}
catch {{ shared = shareBuffer(KEY, new SharedArrayBuffer(16)); }}
const meta = new Int32Array(shared);
const myId = Atomics.add(meta, 0, 1);

const server = serve({{ host: '127.0.0.1', port: {port}, threads: 2 }}, () => new Response('id:' + myId));
"#,
        key = key,
        port = port,
    );
    std::fs::write(&entry, source).unwrap();

    spawn_runtime(root, entry);
    let client = std::thread::spawn(move || {
        wait_for_port(port, Duration::from_secs(20));
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut ids = std::collections::BTreeSet::new();
        let mut i = 0;
        while ids.len() < 2 && Instant::now() < deadline {
            let response = http_get(port, &format!("/r{i}"));
            if let Some(id) = response.split("id:").nth(1) {
                ids.insert(id.trim().to_string());
            }
            i += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        ids
    });

    let ids = client.join().unwrap();
    assert!(
        ids.len() >= 2,
        "threads: 2 must run the handler in two worker runtimes, saw ids: {ids:?}"
    );
}

/// `server.passConnection(connId, channel)` detaches a live socket from the
/// handler's server and hands it to a `Worker` (running `serve({ adopt })`),
/// which then answers the next request on that connection.
#[test]
fn pass_connection_hands_a_socket_to_a_worker() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-workers-handoff");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let channel = format!("jsrex-handoff-{port}-{}", std::process::id());

    let worker_entry = dir.join("handoff-worker.mjs");
    std::fs::write(
        &worker_entry,
        format!(
            r#"
import {{ serve, Response }} from 'rt:net';
serve({{ adopt: {channel:?} }}, () => new Response('served-by-worker'));
"#,
            channel = channel,
        ),
    )
    .unwrap();

    let parent_entry = dir.join("handoff-parent.mjs");
    std::fs::write(
        &parent_entry,
        format!(
            r#"
import {{ serve }} from 'rt:net';
import {{ Worker }} from 'rt:workers';
const worker = new Worker({worker:?});
const server = serve({{ host: '127.0.0.1', port: {port} }}, (req) => {{
  server.passConnection(req.connId, {channel:?});
  return null;
}});
"#,
            worker = worker_entry.to_str().unwrap(),
            channel = channel,
            port = port,
        ),
    )
    .unwrap();

    let (ready_tx, ready_rx) = mpsc::channel();
    {
        let root = root.clone();
        let entry = parent_entry.clone();
        std::thread::spawn(move || {
            let mut rt = parent_runtime(&root);
            let _ = ready_tx.send(());
            if let Err(error) = rt.run_auto(entry.to_str().unwrap()) {
                eprintln!("parent ended: {error}");
            }
        });
    }
    let _ = ready_rx.recv_timeout(Duration::from_secs(5));

    let client = std::thread::spawn(move || {
        wait_for_port(port, Duration::from_secs(20));
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        // The first request's connection is handed to the worker; that request
        // itself was parsed here, so the worker answers the next one on it.
        stream
            .write_all(b"GET /route HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        stream
            .write_all(b"GET /hello HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut buf = String::new();
        let _ = stream.read_to_string(&mut buf);
        buf
    });

    let response = client.join().unwrap();
    assert!(
        response.contains("served-by-worker"),
        "the worker should have answered the passed connection, got: {response}"
    );
    assert!(
        !response.contains("HTTP/1.1 500"),
        "no server error on the handed-off connection: {response}"
    );
}
