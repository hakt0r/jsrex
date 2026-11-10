use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use rt_core::Runtime;
use rt_net::{
    accept_key, encode_frame, parse_frame, Assembler, Frame, Incoming, OP_CLOSE, OP_TEXT,
};

use super::support::{free_port, https_identity, js_string, repo_root, BOUND};

/// WebSocket end to end through the JS `serve()` path: a JS handler accepts the
/// upgrade with `upgrade(request)` and returns `ws.response`; the connection then
/// speaks frames, the handler echoes a text message via `ws.send`, and a client
/// close is echoed back.
#[test]
fn serve_upgrades_and_echoes_websocket_frames() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-websocket");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("ws.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, upgrade, Response }} from "rt:std";

const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  const ws = upgrade(req);
  if (!ws) return new Response("not-a-websocket");
  echo(ws);
  return ws.response;
}});

let closedAt = 0;
async function echo(ws) {{
  for await (const frame of ws.frames()) {{
    if (frame.type === "text") await ws.send("echo:" + frame.data);
  }}
  closedAt = Date.now();
}}

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (closedAt !== 0 && Date.now() - closedAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
console.log("engine-websocket: done");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        handshake(&mut stream, key);

        let head = read_handshake(&mut stream);
        assert!(head.starts_with("HTTP/1.1 101 "), "not an upgrade:\n{head}");
        let expected = format!("sec-websocket-accept: {}", accept_key(key));
        assert!(
            head.to_ascii_lowercase()
                .contains(&expected.to_ascii_lowercase()),
            "wrong accept key:\n{head}"
        );

        let mask = [0x11, 0x22, 0x33, 0x44];
        stream
            .write_all(&encode_frame(OP_TEXT, true, b"hello", Some(mask)))
            .unwrap();
        let mut buf = Vec::new();
        let frame = read_frame(&mut stream, &mut buf);
        assert_eq!(frame.opcode, OP_TEXT);
        assert_eq!(frame.payload, b"echo:hello");

        stream
            .write_all(&encode_frame(
                OP_CLOSE,
                true,
                &1000u16.to_be_bytes(),
                Some(mask),
            ))
            .unwrap();
        let echoed = read_frame(&mut stream, &mut buf);
        assert_eq!(echoed.opcode, OP_CLOSE);

        let mut tail = [0u8; 1];
        assert_eq!(
            stream.read(&mut tail).unwrap_or(0),
            0,
            "server did not close cleanly"
        );
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("websocket serve module should run cleanly");
    client.join().unwrap();
}

/// A JS server `ws.send()` larger than one transmit slot (16 KiB) round-trips
/// through the plaintext `serve` path: `NetServer::ws_emit` fragments it into
/// RFC 6455 continuation frames and the client reassembles the whole message.
#[test]
fn serve_fragments_large_websocket_messages() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-websocket-large");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("ws_large.mjs");
    let port = free_port();
    const SIZE: usize = 40_000;

    let source = format!(
        r#"
import {{ serve, upgrade, Response }} from "rt:std";

const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  const ws = upgrade(req);
  if (!ws) return new Response("not-a-websocket");
  echo(ws);
  return ws.response;
}});

let sentAt = 0;
async function echo(ws) {{
  for await (const frame of ws.frames()) {{
    if (frame.type === "text") {{
      await ws.send("Z".repeat({size}));
      sentAt = Date.now();
    }}
  }}
}}

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (sentAt !== 0 && Date.now() - sentAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
console.log("engine-websocket-large: done");
"#,
        port = port,
        size = SIZE,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        handshake(&mut stream, "dGhlIHNhbXBsZSBub25jZQ==");
        let head = read_handshake(&mut stream);
        assert!(head.starts_with("HTTP/1.1 101 "), "not an upgrade:\n{head}");

        let mask = [0x11, 0x22, 0x33, 0x44];
        stream
            .write_all(&encode_frame(OP_TEXT, true, b"go", Some(mask)))
            .unwrap();

        let mut asm = Assembler::for_client(SIZE + 16);
        let mut buf = Vec::new();
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let consumed = asm.feed(&buf, &mut events).expect("assemble");
            buf.drain(..consumed);
            if let Some(Incoming::Message(msg)) = events.first() {
                assert_eq!(msg.as_bytes().len(), SIZE);
                assert!(msg.as_bytes().iter().all(|b| *b == b'Z'));
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out reassembling the large message"
            );
            let mut chunk = [0u8; 8192];
            let n = stream.read(&mut chunk).expect("read");
            assert!(n > 0, "server closed before the message arrived");
            buf.extend_from_slice(&chunk[..n]);
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("large-frame module should run cleanly");
    client.join().unwrap();
}

/// Track K end to end: a JS `serve({ tls })` upgrades an HTTPS request, and a JS
/// `wss://` client (its own runtime/thread) echoes a frame through the same
/// `op_http_ws_*` upgrade/events seam.
#[test]
fn wss_client_echoes_through_https_upgrade() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-wss");
    std::fs::create_dir_all(&dir).unwrap();
    let (cert_pem, key_pem) = https_identity();
    let port = free_port();

    let server_entry = dir.join("wss_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, upgrade, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => {{
    const ws = upgrade(req);
    if (!ws) return new Response("not-a-websocket");
    echo(ws);
    return ws.response;
  }},
);

async function echo(ws) {{
  for await (const frame of ws.frames()) {{
    if (frame.type === "text") await ws.send("echo:" + frame.data);
  }}
}}
"#,
        port = port,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let client_entry = dir.join("wss_client.mjs");
    let client_src = format!(
        r#"
import {{ WebSocket }} from "rt:std";

const ca = {cert};
let ok = false;
let lastErr = null;
for (let i = 0; i < 60 && !ok; i++) {{
  try {{
    const ws = new WebSocket("wss://127.0.0.1:{port}/", {{ caCert: ca }});
    await ws.ready;
    await ws.send("wss-hello");
    const frame = await ws.recv();
    if (frame.type !== "text" || frame.data !== "echo:wss-hello") {{
      throw new Error("frame = " + JSON.stringify(frame));
    }}
    await ws.close(1000, "bye");
    ok = true;
  }} catch (e) {{
    lastErr = e;
    await new Promise((r) => setTimeout(r, 100));
  }}
}}
if (!ok) throw lastErr ?? new Error("wss round-trip failed");
console.log("engine-wss: ok");
"#,
        port = port,
        cert = js_string(&cert_pem),
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("wss client module should run cleanly");

    // The server thread is a daemon; process exit reaps it.
    let _ = server_thread;
}

/// Binary send/recv through the JS surfaces: `ArrayBuffer`, typed arrays and
/// `Blob` all reach the server as bytes and come back as a `Uint8Array`.
#[test]
fn client_round_trips_arraybuffer_typed_array_and_blob() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-websocket-binary");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();

    let server_entry = dir.join("binary_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, upgrade, Response }} from "rt:std";

serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  const ws = upgrade(req);
  if (!ws) return new Response("not-a-websocket");
  echo(ws);
  return ws.response;
}});

async function echo(ws) {{
  for await (const frame of ws.frames()) {{
    if (frame.type === "text") await ws.send("echo:" + frame.data);
    else if (frame.type === "binary") await ws.send(frame.data);
  }}
}}
"#,
        port = port,
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let client_entry = dir.join("binary_client.mjs");
    let client_src = format!(
        r#"
import {{ WebSocket }} from "rt:std";

const bytes = (value) => Array.from(new Uint8Array(value.buffer ?? value, value.byteOffset ?? 0, value.byteLength ?? value.length));

let ok = false;
let lastErr = null;
for (let i = 0; i < 60 && !ok; i++) {{
  try {{
    const ws = new WebSocket("ws://127.0.0.1:{port}/");
    await ws.ready;
    const cases = [
      [new Uint8Array([1, 2, 3, 4]), [1, 2, 3, 4]],
      [new Uint8Array([5, 6, 7]).buffer, [5, 6, 7]],
      [new Blob([new Uint8Array([8, 9, 10])]), [8, 9, 10]],
    ];
    for (const [sent, expected] of cases) {{
      await ws.send(sent);
      const frame = await ws.recv();
      if (frame.type !== "binary") throw new Error("not binary: " + frame.type);
      const got = bytes(frame.data);
      if (got.join(",") !== expected.join(",")) throw new Error("payload = " + got);
    }}
    await ws.close(1000, "bye");
    ok = true;
  }} catch (e) {{
    lastErr = e;
    await new Promise((r) => setTimeout(r, 100));
  }}
}}
if (!ok) throw lastErr ?? new Error("binary round-trip failed");
console.log("engine-websocket-binary: ok");
"#,
        port = port,
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("binary websocket module should run cleanly");

    let _ = server_thread;
}

/// A peer that vanishes without a close frame (a closed tab) must still end the
/// server's `frames()` loop, so handlers that clean up after the loop run.
#[test]
fn serve_ends_frames_when_the_peer_disappears_without_a_close_frame() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-websocket-eof");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("ws_eof.mjs");
    let marker = dir.join("closed");
    let _ = std::fs::remove_file(&marker);
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, upgrade, Response }} from "rt:std";
import {{ writeFile }} from 'rt:io';

const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  const ws = upgrade(req);
  if (!ws) return new Response("not-a-websocket");
  watch(ws);
  return ws.response;
}});

let closedAt = 0;
async function watch(ws) {{
  for await (const frame of ws.frames()) {{}}
  await writeFile("{marker}", "closed");
  closedAt = Date.now();
}}

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (closedAt !== 0) break;
  await new Promise((r) => setTimeout(r, 5));
}}
console.log("engine-websocket-eof: done");
"#,
        port = port,
        marker = marker.display(),
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        handshake(&mut stream, "dGhlIHNhbXBsZSBub25jZQ==");
        let head = read_handshake(&mut stream);
        assert!(head.starts_with("HTTP/1.1 101 "), "not an upgrade:\n{head}");
        drop(stream);
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("eof websocket module should run cleanly");
    client.join().unwrap();
    assert!(
        marker.exists(),
        "an abrupt peer close did not end the frames() loop"
    );
}

fn connect(port: u16) -> TcpStream {
    let start = Instant::now();
    loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => return stream,
            Err(_) if start.elapsed() < Duration::from_secs(4) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("client connect failed: {error}"),
        }
    }
}

fn handshake(stream: &mut TcpStream, key: &str) {
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
}

fn read_handshake(stream: &mut TcpStream) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        assert!(Instant::now() < deadline, "timed out reading the handshake");
        let n = stream.read(&mut chunk).expect("read handshake");
        assert!(n > 0, "server closed during the handshake");
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn read_frame(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut chunk = [0u8; 4096];
    loop {
        if let Some((frame, used)) = parse_frame(buf, false).expect("parse server frame") {
            buf.drain(..used);
            return frame;
        }
        assert!(
            Instant::now() < deadline,
            "timed out reading a server frame"
        );
        let n = stream.read(&mut chunk).expect("read");
        assert!(n > 0, "server closed before sending a frame");
        buf.extend_from_slice(&chunk[..n]);
    }
}
