use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rt_core::Runtime;

use super::super::support::{free_port, repo_root, run_bounded, BOUND};
use super::upstream_body::read_request_body;

struct Upstream {
    port: u16,
    handle: std::thread::JoinHandle<()>,
    received: Option<mpsc::Receiver<Vec<u8>>>,
}

impl Upstream {
    fn capture() -> Self {
        let port = free_port();
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let (sender, receiver) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let body = read_request_body(&mut stream);
                let _ = sender.send(body);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
                let _ = stream.flush();
            }
        });
        Self {
            port,
            handle,
            received: Some(receiver),
        }
    }

    fn answer(response: Vec<u8>) -> Self {
        let port = free_port();
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        Self {
            port,
            handle,
            received: None,
        }
    }

    fn join(self) {
        self.handle.join().unwrap();
    }
}

fn pseudo_random(len: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn redirect_response() -> Vec<u8> {
    b"HTTP/1.1 302 Found\r\nLocation: /api/schema/abc\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        .to_vec()
}

fn proxy_source(proxy_port: u16, upstream_port: u16, serve_import: &str, extra: &str) -> String {
    format!(
        r#"
import {{ serve }} from "{serve_import}"
import {{ router }} from "rt:std"

const routes = router()
routes.proxy("*", "http://127.0.0.1:{upstream_port}")
const drained = "/__jsrex_drained"
let handled = 0
let drainedNow = false
serve({{ host: "127.0.0.1", port: {proxy_port}{extra} }}, (req) => {{
  if (new URL(req.url, "http://localhost").pathname === drained) {{
    drainedNow = true
    return new Response(null, {{ status: 204 }})
  }}
  handled += 1
  return routes.handler(req)
}})

const start = Date.now()
while (!drainedNow && Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick()
  await new Promise((r) => setTimeout(r, 1))
}}
console.log("engine-proxy: done")
"#,
        serve_import = serve_import,
        upstream_port = upstream_port,
        proxy_port = proxy_port,
        extra = extra,
        bound_ms = BOUND.as_millis(),
    )
}

fn run_proxy(tag: &str, upstream_response: Vec<u8>) -> Vec<u8> {
    let upstream = Upstream::answer(upstream_response);
    let upstream_port = upstream.port;
    let proxy_port = free_port();
    let source = proxy_source(proxy_port, upstream_port, "rt:std", "");

    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", proxy_port)) {
                Ok(mut stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(250)))
                        .unwrap();
                    stream
                        .write_all(b"GET /api/schema HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n\r\n")
                        .unwrap();
                    let response = read_response(&mut stream, BOUND);
                    drop(stream);
                    announce_drained(proxy_port);
                    return response;
                }
                Err(_) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("proxy client connect failed: {error}"),
            }
        }
    });

    run_bounded(tag, &source);
    upstream.join();
    client.join().unwrap()
}

/// Read one whole response, then return. Framing decides when the body is
/// complete, so a slow or loaded server is not mistaken for EOF; a read timeout
/// is a pause, not the end of the body.
fn read_response(stream: &mut TcpStream, deadline: Duration) -> Vec<u8> {
    let end = Instant::now() + deadline;
    let mut response = Vec::new();
    let mut chunk = [0u8; 8192];
    while Instant::now() < end && !response_complete(&response) {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => response.extend_from_slice(&chunk[..read]),
            Err(ref error) if is_timeout(error) => {}
            Err(_) => break,
        }
    }
    response
}

fn response_complete(response: &[u8]) -> bool {
    let Some(head_end) = response.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&response[..head_end]).to_ascii_lowercase();
    let body = &response[head_end + 4..];
    if head.contains("transfer-encoding: chunked") {
        return dechunk(body).is_some();
    }
    match head_length(&head) {
        Some(length) => body.len() >= length,
        None => false,
    }
}

fn head_length(head: &str) -> Option<usize> {
    head.lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse().ok())
}

/// Tell the module its response is on the wire, so it can stop ticking. The
/// sentinel is dispatched strictly after the client has the whole body, which a
/// timer cannot promise on a loaded machine. It is repeated because the
/// listener may still be re-arming when the first attempt lands; the module
/// stops answering as soon as it has seen one.
fn announce_drained(port: u16) {
    for _ in 0..1000 {
        let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
            return;
        };
        let request =
            b"GET /__jsrex_drained HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n\r\n";
        if stream
            .write_all(request)
            .and_then(|()| stream.flush())
            .is_err()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn is_timeout(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

fn split_head(response: &[u8]) -> (&[u8], &[u8]) {
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
        .unwrap_or(response.len());
    response.split_at(split)
}

fn dechunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n")?;
        let line = std::str::from_utf8(&body[..line_end]).ok()?;
        let size = usize::from_str_radix(line, 16).ok()?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Some(out);
        }
        if body.len() < size + 2 {
            return None;
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

fn chunked_body(response: &[u8]) -> Vec<u8> {
    let (head, body) = split_head(response);
    let head = String::from_utf8_lossy(head).to_ascii_lowercase();
    assert!(
        head.contains("transfer-encoding: chunked"),
        "not a chunked response: {head}"
    );
    dechunk(body).unwrap_or_else(|| {
        let tail = String::from_utf8_lossy(&body[body.len().saturating_sub(64)..]);
        panic!(
            "chunked body never terminated ({} bytes, tail {tail:?})",
            body.len()
        )
    })
}

fn gzip_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    let chunks: Vec<&[u8]> = data.chunks(65_535).collect();
    for (index, chunk) in chunks.iter().enumerate() {
        let len = chunk.len() as u16;
        out.push((index + 1 == chunks.len()) as u8);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[test]
fn proxy_forwards_a_large_streamed_request_body() {
    let payload = pseudo_random(1024 * 1024);
    let upstream = Upstream::capture();
    let upstream_port = upstream.port;
    let proxy_port = free_port();
    let source = proxy_source(proxy_port, upstream_port, "rt:std", "");
    let sent = payload.clone();

    let client = std::thread::spawn(move || {
        let mut request = format!(
            "POST /jmap/upload/c/ HTTP/1.1\r\nHost: mail.hazel.example\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            sent.len()
        )
        .into_bytes();
        request.extend_from_slice(&sent);
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", proxy_port)) {
                Ok(mut stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(10)))
                        .unwrap();
                    stream.write_all(&request).unwrap();
                    let response = read_response(&mut stream, BOUND);
                    drop(stream);
                    announce_drained(proxy_port);
                    return response;
                }
                Err(_) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("proxy client connect failed: {error}"),
            }
        }
    });

    run_bounded("proxy-upload", &source);
    let received = upstream
        .received
        .as_ref()
        .unwrap()
        .recv_timeout(Duration::from_secs(5))
        .expect("upstream body");
    let response = client.join().unwrap();
    assert!(
        String::from_utf8_lossy(&response).starts_with("HTTP/1.1 200"),
        "unexpected response: {}",
        String::from_utf8_lossy(&response)
    );
    assert_eq!(received.len(), payload.len(), "upstream body was truncated");
    assert_eq!(received, payload, "upstream body differs from the upload");
    upstream.handle.join().unwrap();
}

#[test]
fn proxy_relays_a_bodyless_redirect() {
    let response = run_proxy("proxy-redirect", redirect_response());
    let head = String::from_utf8_lossy(&response).to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 302"), "unexpected head: {head}");
    assert!(
        head.contains("location: /api/schema/abc"),
        "missing location: {head}"
    );
    assert!(
        chunked_body(&response).is_empty(),
        "a redirect carries no body"
    );
}

#[test]
fn proxy_relays_a_large_decoded_body() {
    let payload = b"jsrex proxy gzip payload ".repeat(4_000);
    let gzip = gzip_stored(&payload);
    let mut upstream = format!(
        "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        gzip.len()
    )
    .into_bytes();
    upstream.extend_from_slice(&gzip);

    let response = run_proxy("proxy-gzip", upstream);
    let head = String::from_utf8_lossy(&response).to_ascii_lowercase();
    assert!(
        !head.contains("content-encoding"),
        "decoded body kept its encoding: {head}"
    );
    assert_eq!(chunked_body(&response), payload);
}

#[test]
fn fetch_completes_a_zero_length_body() {
    let upstream = Upstream::answer(redirect_response());
    let port = upstream.port;
    let source = format!(
        r#"
import {{ fetch }} from "rt:std"

const res = await fetch("http://127.0.0.1:{port}/api/schema", {{ redirect: "manual" }})
const first = await res.body.getReader().read()
ok(first.done === true, "zero-length body was not done")
ok(res.status === 302, "status was " + res.status)
"#,
    );
    run_bounded("fetch-zero-length", &source);
    upstream.join();
}

#[test]
fn h2c_proxy_relays_a_bodyless_redirect() {
    let upstream = Upstream::answer(redirect_response());
    let upstream_port = upstream.port;
    let proxy_port = free_port();
    let dir = std::env::temp_dir().join("jsrex-engine-proxy-h2c");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("proxy.mjs");
    let source = proxy_source(proxy_port, upstream_port, "rt:http", ", h2c: true");
    std::fs::write(&entry, source).unwrap();

    let server_root = repo_root();
    let server = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(entry.to_str().unwrap());
    });

    let client_source = format!(
        r#"
import {{ fetch }} from "rt:std"

let last = null
for (let i = 0; i < 60; i++) {{
  try {{
    const res = await fetch("http://127.0.0.1:{proxy_port}/api/schema", {{ h2c: true, redirect: "manual" }})
    const body = await res.text()
    eq(res.status, 302, "status")
    eq(body, "", "body")
    await fetch("http://127.0.0.1:{proxy_port}/__jsrex_drained", {{ h2c: true }}).catch(() => {{}})
    console.log("engine-proxy-h2c: ok")
    last = null
    break
  }} catch (error) {{
    last = error
    await new Promise((r) => setTimeout(r, 100))
  }}
}}
if (last) throw last
"#,
    );
    run_bounded("proxy-h2c", &client_source);
    upstream.join();
    drop(server);
}
