use super::*;

/// A peer that vanishes without a close frame (a closed tab) must still end the
/// server's `frames()` loop, so handlers that clean up after the loop run.
#[test]
pub(crate) fn serve_ends_frames_when_the_peer_disappears_without_a_close_frame() {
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


pub(crate) fn connect(port: u16) -> TcpStream {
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


pub(crate) fn handshake(stream: &mut TcpStream, key: &str) {
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
}


pub(crate) fn read_handshake(stream: &mut TcpStream) -> String {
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


pub(crate) fn read_frame(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Frame {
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
