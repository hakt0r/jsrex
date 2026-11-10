use std::io::{Read, Write};
use std::time::Duration;

use rt_core::Runtime;
use rt_net::accept_key;

use super::support::{free_port, repo_root};

/// Closing a client while `recv()` is parked must cancel the pending read: the
/// recv promise resolves with a close frame and the runtime can exit.
#[test]
fn client_close_cancels_a_pending_recv() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-ws-close");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("ws_close.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ WebSocket }} from "rt:net";

const ws = new WebSocket("ws://127.0.0.1:{port}/");
await ws.ready;
const pending = ws.recv();
await new Promise((r) => setTimeout(r, 50));
await ws.close(1000, "bye");
const frame = await pending;
if (frame.type !== "close") throw new Error("pending recv did not resolve close: " + JSON.stringify(frame));
console.log("engine-ws-close: ok");
"#,
        port = port,
    );
    std::fs::write(&entry, source).unwrap();

    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut chunk = [0u8; 1024];
        let mut buf = Vec::new();
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut chunk).expect("read handshake");
            assert!(n > 0, "client closed during the handshake");
            buf.extend_from_slice(&chunk[..n]);
        }
        let text = String::from_utf8_lossy(&buf).into_owned();
        let key = text
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("sec-websocket-key")
                    .then(|| value.trim().to_string())
            })
            .expect("client sent no Sec-WebSocket-Key");
        let reply = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_key(&key)
        );
        stream.write_all(reply.as_bytes()).unwrap();
        let mut tail = Vec::new();
        let _ = stream.read_to_end(&mut tail);
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("close-while-recv module should run cleanly");
    server.join().unwrap();
}
