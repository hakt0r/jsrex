//! Engine-gated smoke for explicit request forwarding (ADR-0007).
//!
//! The parent parses `/hello`, forwards it over a named channel instead of
//! rerouting the connection, and relays the worker's response. The same parent
//! still answers its own requests, and the whole run is bounded.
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

fn read_until(stream: &mut TcpStream, needle: &str, deadline: Duration) -> String {
    let end = Instant::now() + deadline;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if Instant::now() >= end {
            break;
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&buf).contains(needle) {
                    break;
                }
            }
            Err(ref error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn request(stream: &mut TcpStream, head: &str, needle: &str) -> String {
    stream.write_all(head.as_bytes()).unwrap();
    read_until(stream, needle, Duration::from_secs(10))
}

#[test]
fn request_forward_is_answered_by_a_worker() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-workers-forward-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let channel = format!("jsrex-forward-{port}-{}", std::process::id());

    let worker_entry = dir.join("forward-worker.mjs");
    std::fs::write(
        &worker_entry,
        format!(
            r#"
import {{ adoptRequests, Response }} from 'rt:net';

for await (const call of adoptRequests({channel:?})) {{
  call.respond(new Response('forwarded:' + (call.request.headers.get('x-routed') ?? '')));
}}
"#,
            channel = channel,
        ),
    )
    .unwrap();

    let parent_entry = dir.join("forward-parent.mjs");
    std::fs::write(
        &parent_entry,
        format!(
            r#"
import {{ serve, Response }} from 'rt:net';
import {{ Worker }} from 'rt:workers';

const worker = new Worker({worker:?});
const server = serve({{ host: '127.0.0.1', port: {port} }}, (req) => {{
  if (req.url !== '/hello') return new Response('parent:' + req.url);
  return req.forward({channel:?});
}});
setTimeout(() => {{
  worker.terminate();
  server.close();
}}, 2000);
"#,
            worker = worker_entry.to_str().unwrap(),
            channel = channel,
            port = port,
        ),
    )
    .unwrap();

    let parent_thread = {
        let root = root.clone();
        let entry = parent_entry.clone();
        std::thread::spawn(move || {
            let mut runtime = parent_runtime(&root);
            if let Err(error) = runtime.run_auto(entry.to_str().unwrap()) {
                eprintln!("parent ended: {error}");
            }
        })
    };

    let mut stream = {
        wait_for_port(port, Duration::from_secs(20));
        TcpStream::connect(("127.0.0.1", port)).expect("connect")
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();

    let forwarded = request(
        &mut stream,
        "GET /hello HTTP/1.1\r\nHost: x\r\nX-Routed: abc\r\nConnection: keep-alive\r\n\r\n",
        "forwarded:abc",
    );
    assert!(
        forwarded.contains("forwarded:abc"),
        "the worker should have answered the forwarded request, got: {forwarded}"
    );
    assert!(
        !forwarded.contains("HTTP/1.1 500"),
        "no server error on the forwarded response: {forwarded}"
    );

    let local = request(
        &mut stream,
        "GET /local HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        "parent:/local",
    );
    assert!(
        local.contains("parent:/local"),
        "the parent should still answer its own requests, got: {local}"
    );

    parent_thread.join().expect("parent runtime thread joins");
}
