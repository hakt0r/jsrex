use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rt_core::Runtime;

use super::support::{free_port, repo_root};

/// Socket handoff, end to end: a runtime accepts a connection and passes the raw
/// socket to a *worker* runtime over a handoff channel; the worker adopts it and
/// serves it, and the client sees the worker's bytes — with the request the
/// acceptor never read.
#[test]
fn accepted_socket_is_passed_to_a_worker_runtime() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-smoke");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let channel = format!(
        "jsrex-handoff-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );

    let worker_entry = dir.join("handoff-worker.mjs");
    std::fs::write(
        &worker_entry,
        format!(
            r#"
import {{ serve, Response }} from 'rt:net';
serve({{ adopt: '{channel}' }}, () => new Response('served-by-worker', {{ status: 200 }}));
"#
        ),
    )
    .unwrap();

    let parent_entry = dir.join("handoff-parent.mjs");
    std::fs::write(
        &parent_entry,
        format!(
            r#"
import {{ serve }} from 'rt:net';
const server = serve({{ host: '127.0.0.1', port: {port}, passTo: '{channel}' }});
console.log('listening:' + server.port);
"#
        ),
    )
    .unwrap();

    // Worker first, so its adopt server is polling before the parent accepts.
    let root_w = root.clone();
    let w = worker_entry.clone();
    let _worker = std::thread::spawn(move || {
        let mut rt = Runtime::new(&root_w);
        if let Err(e) = rt.run_auto(w.to_str().unwrap()) {
            eprintln!("WORKER ERR: {e}");
        }
    });
    std::thread::sleep(Duration::from_millis(300));

    let root_p = root.clone();
    let p = parent_entry.clone();
    let _parent = std::thread::spawn(move || {
        let mut rt = Runtime::new(&root_p);
        if let Err(e) = rt.run_auto(p.to_str().unwrap()) {
            eprintln!("PARENT ERR: {e}");
        }
    });
    std::thread::sleep(Duration::from_millis(300));

    let mut client = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .expect("write request");
    let mut buf = Vec::new();
    let _ = client.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    assert!(
        text.contains("200 OK") && text.ends_with("served-by-worker"),
        "worker should have served the passed connection, got: {text}"
    );
}

/// Passing an unknown connection surfaces an error (it must not silently drop).
#[test]
fn passing_an_unknown_connection_throws() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-smoke");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("handoff-fail.mjs");

    let source = r#"
import { serve } from 'rt:net';
const server = serve({ host: '127.0.0.1', port: 0 }, () => null);
let threw = false;
try {
  server.passConnection(999999, 'nobody');
} catch (e) {
  threw = true;
}
if (!threw) throw new Error('passConnection of an unknown connection must throw');
console.log('PASS-ERR');
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("the unknown-connection error should surface, not be swallowed");
}
