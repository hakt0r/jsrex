//! Engine-gated smoke for moving an already-upgraded `ws://` connection to a
//! `Worker` over the in-process state plane. The fd plane refuses upgraded
//! connections, so `server.passConnection` must pick the typed plane instead.
#![cfg(feature = "engine-core")]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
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

fn read_until(stream: &mut TcpStream, needle: &str, timeout: Duration) -> String {
    stream
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let deadline = Instant::now() + timeout;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while Instant::now() < deadline {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&buf).contains(needle) {
                    break;
                }
            }
            Err(_) => {}
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn websocket_echo(port: u16, payload: &str) -> String {
    wait_for_port(port, Duration::from_secs(20));
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let handshake = concat!(
        "GET /ws HTTP/1.1\r\n",
        "Host: x\r\n",
        "Upgrade: websocket\r\n",
        "Connection: Upgrade\r\n",
        "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
        "Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(handshake.as_bytes()).unwrap();
    let accepted = read_until(&mut stream, "\r\n\r\n", Duration::from_secs(5));
    assert!(
        accepted.starts_with("HTTP/1.1 101"),
        "upgrade answered: {accepted}"
    );

    std::thread::sleep(Duration::from_millis(600));
    let mut frame = vec![0x81u8, 0x80 | payload.len() as u8, 0, 0, 0, 0];
    frame.extend_from_slice(payload.as_bytes());
    stream.write_all(&frame).unwrap();
    read_until(&mut stream, "echo:", Duration::from_secs(5))
}

/// The handler upgrades, then passes the now-upgraded connection to a Worker's
/// `serve({ adopt })`; the worker's `server.adopted()` yields the live socket and
/// echoes the client's next frame. The parent-side `ServerWebSocket` is closed by
/// the successful pass.
#[test]
fn ws_handoff_moves_an_upgraded_connection_to_a_worker_on_the_state_plane() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-workers-ws-handoff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let channel = format!("jsrex-ws-handoff-{port}-{}", std::process::id());
    let state_key = format!("jsrex-ws-handoff-state-{port}-{}", std::process::id());

    let worker_entry = dir.join("ws-handoff-worker.mjs");
    std::fs::write(
        &worker_entry,
        format!(
            r#"
import {{ serve }} from 'rt:net';
import {{ openSharedBuffer }} from 'rt:workers';
const state = new Int32Array(openSharedBuffer({state_key:?}));
const server = serve({{ adopt: {channel:?} }}, () => null);
(async () => {{
  for await (const ws of server.adopted()) {{
    for await (const frame of ws.frames()) {{
      if (frame.type === 'text') await ws.send('echo:' + frame.data + ':state=' + Atomics.load(state, 0));
    }}
  }}
}})();
"#,
            state_key = state_key,
            channel = channel,
        ),
    )
    .unwrap();

    let parent_entry = dir.join("ws-handoff-parent.mjs");
    std::fs::write(
        &parent_entry,
        format!(
            r#"
import {{ serve, upgrade }} from 'rt:net';
import {{ Worker, shareBuffer }} from 'rt:workers';
const state = new Int32Array(shareBuffer({state_key:?}, new SharedArrayBuffer(4)));
const worker = new Worker({worker:?});
const server = serve({{ host: '127.0.0.1', port: {port} }}, (req) => {{
  const ws = upgrade(req);
  if (!ws) return null;
  setTimeout(() => {{
    server.passConnection(req.connId, {channel:?});
    Atomics.store(state, 0, ws.readyState);
  }}, 200);
  return ws.response;
}});
"#,
            state_key = state_key,
            worker = worker_entry.to_str().unwrap(),
            channel = channel,
            port = port,
        ),
    )
    .unwrap();

    let entry = parent_entry.clone();
    std::thread::spawn(move || {
        let mut rt = parent_runtime(&root);
        if let Err(error) = rt.run_auto(entry.to_str().unwrap()) {
            eprintln!("parent ended: {error}");
        }
    });

    let response = websocket_echo(port, "ping");
    assert!(
        response.contains("echo:ping:state=3"),
        "the worker should echo on the adopted socket after the sender closed its JS socket, got: {response}"
    );
}
