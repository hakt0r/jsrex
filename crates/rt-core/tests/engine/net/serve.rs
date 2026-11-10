use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use rt_core::Runtime;

use super::super::support::{free_port, read_until, repo_root, run_bounded, unique_dir, BOUND};

const REJECT_WINDOW_MS: u128 = 1_000;

/// A real `serve` handler round-trip: JS `serve(config, handler)` answers a
/// client request through the tick's `__dispatch` → user handler →
/// `op_net_respond` path, with the response serialized onto the ring.
#[test]
fn serve_round_trips_through_the_js_handler() {
    let root = repo_root();
    let dir = unique_dir("serve");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("serve.mjs");

    // A port that no other test in this process has been handed.
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  handled++;
  handledAt = Date.now();
  return new Response("pong:" + req.url, {{ headers: {{ "x-method": req.method }} }});
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 250) break;
  await new Promise((r) => setTimeout(r, 5));
}}

if (handled !== 1) throw new Error("handler invocations = " + handled);
console.log("engine-serve: ok, port =", server.port);
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    // A plain TCP client; retries until the server has bound.
    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    stream.set_read_timeout(Some(BOUND)).unwrap();
                    stream
                        .write_all(
                            b"GET /hello HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                    let mut response = String::new();
                    let _ = stream.read_to_string(&mut response);
                    return response;
                }
                Err(_) if start.elapsed() < BOUND => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("serve module should answer the client");

    let response = client.join().unwrap();
    assert!(
        response.contains("pong:/hello"),
        "unexpected response:\n{response}"
    );
    assert!(
        response.to_ascii_lowercase().contains("x-method: get"),
        "handler header missing:\n{response}"
    );
}

/// The default (no `threads`) path is **one handler runtime with shared state**:
/// two requests answered on two different connections observe the *same*
/// module-scope counter, so the second sees the state the first left behind. A
/// per-connection or per-worker runtime would restart at zero.
#[test]
fn default_serve_shares_one_handler_runtime() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-shared");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("shared.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let seen = 0;
let seenAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, () => {{
  seen += 1;
  seenAt = Date.now();
  return new Response("seen:" + seen);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (seen >= 2 && Date.now() - seenAt > 250) break;
  await new Promise((r) => setTimeout(r, 5));
}}
console.log("engine-shared: ok");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    stream.set_read_timeout(Some(BOUND)).unwrap();
                    stream
                        .write_all(
                            b"GET /a HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                    let mut first = String::new();
                    let _ = stream.read_to_string(&mut first);
                    let mut second = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    second.set_read_timeout(Some(BOUND)).unwrap();
                    second
                        .write_all(
                            b"GET /b HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                    let mut second_text = String::new();
                    let _ = second.read_to_string(&mut second_text);
                    return (first, second_text);
                }
                Err(_) if start.elapsed() < BOUND => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("serve module should answer the client");

    let (first, second) = client.join().unwrap();
    assert!(first.contains("seen:1"), "first response:\n{first}");
    assert!(
        second.contains("seen:2"),
        "the second request must see the first handler's state — one shared runtime:\n{second}"
    );
}

/// Keep-alive: two sequential requests pipelined on one connection get two
/// responses.
#[test]
fn keep_alive_serves_two_requests_on_one_connection() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-keepalive");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("keepalive.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  handled++;
  handledAt = Date.now();
  return new Response("resp:" + req.url);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled >= 2 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (handled !== 2) throw new Error("handler invocations = " + handled);
console.log("engine-keepalive: ok");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(100)))
                        .unwrap();
                    stream
                        .write_all(
                            b"GET /a HTTP/1.1\r\nHost: localhost\r\n\r\nGET /b HTTP/1.1\r\nHost: localhost\r\n\r\n",
                        )
                        .unwrap();
                    return read_until(&mut stream, &["resp:/a", "resp:/b"], BOUND);
                }
                Err(_) if start.elapsed() < BOUND => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("keepalive client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("keep-alive module should run cleanly");

    let response = client.join().unwrap();
    assert!(
        response.contains("resp:/a"),
        "first response missing:\n{response}"
    );
    assert!(
        response.contains("resp:/b"),
        "second response missing:\n{response}"
    );
}

/// A chunked request body is decoded in `rt_net` and handed to the JS handler
/// as one contiguous buffer, including across fragmented receive slots.
#[test]
fn chunked_request_body_reaches_the_js_handler() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-chunked");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("chunked.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  handled++;
  handledAt = Date.now();
  const text = new TextDecoder().decode(req.bodyBytes);
  return new Response("chunked:" + text);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (handled !== 1) throw new Error("handler invocations = " + handled);
console.log("engine-chunked: ok");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(100)))
                        .unwrap();
                    stream
                        .write_all(
                            b"POST /echo HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n6\r\nhello \r\n5\r\nworld\r\n0\r\nX-Trailer: yes\r\n\r\n",
                        )
                        .unwrap();
                    return read_until(&mut stream, &["chunked:hello world"], BOUND);
                }
                Err(_) if start.elapsed() < BOUND => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("chunked module should run cleanly");

    let response = client.join().unwrap();
    assert!(
        response.contains("chunked:hello world"),
        "unexpected response:\n{response}"
    );
}

/// A chunked upload larger than the native request buffer streams into the JS
/// handler chunk by chunk — it is never materialized as one buffer.
#[test]
fn chunked_upload_streams_into_the_js_handler() {
    let port = free_port();
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, async (req) => {{
  let total = 0;
  let chunks = 0;
  for await (const chunk of req.body) {{
    total += chunk.length;
    chunks += 1;
    if (chunk.release) chunk.release();
  }}
  let reused = "no";
  try {{ await req.bytes() }} catch (error) {{ reused = error instanceof TypeError && /already consumed/.test(error.message) ? "yes" : "wrong" }}
  handled++;
  handledAt = Date.now();
  return new Response("streamed:" + total + ":" + chunks + ":" + reused);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 2));
}}
console.log("engine-upload-stream: done");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .write_all(
                b"POST /upload HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let chunk = vec![b'x'; 8192];
        for i in 0..64 {
            stream
                .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .unwrap();
            stream.write_all(&chunk).unwrap();
            stream.write_all(b"\r\n").unwrap();
            if i == 15 {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        stream.write_all(b"0\r\n\r\n").unwrap();
        read_until(&mut stream, &["streamed:"], BOUND)
    });

    run_bounded("upload-stream", &source);
    let response = client.join().unwrap();
    assert!(
        response.contains("streamed:524288:") && response.contains(":yes"),
        "unexpected response:\n{response}"
    );
    let chunks: usize = response
        .split("streamed:524288:")
        .nth(1)
        .and_then(|rest| rest.split(':').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    assert!(
        chunks > 1,
        "the handler saw only {chunks} chunk(s):\n{response}"
    );
}

/// A content-length body split across writes is also a live stream.
#[test]
fn content_length_upload_streams_into_the_js_handler() {
    let port = free_port();
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, async (req) => {{
  let total = 0;
  for await (const chunk of req.body) total += chunk.length;
  handled++;
  handledAt = Date.now();
  return new Response("length:" + total);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 2));
}}
console.log("engine-upload-length: done");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .write_all(
                b"POST /upload HTTP/1.1\r\nHost: localhost\r\nContent-Length: 30000\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let chunk = vec![b'y'; 10000];
        for _ in 0..3 {
            stream.write_all(&chunk).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        read_until(&mut stream, &["length:30000"], BOUND)
    });

    run_bounded("upload-length", &source);
    let response = client.join().unwrap();
    assert!(
        response.contains("length:30000"),
        "unexpected response:\n{response}"
    );
}

/// A slow consumer fills the 256 KiB native bound; the transport pauses and is
/// re-armed once pulls drain the buffer.
#[test]
fn slow_request_consumer_resumes_after_backpressure() {
    let port = free_port();
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, async (req) => {{
  await new Promise((r) => setTimeout(r, 250));
  let total = 0;
  for await (const chunk of req.body) total += chunk.length;
  handled++;
  handledAt = Date.now();
  return new Response("slow:" + total);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 2));
}}
console.log("engine-upload-slow: done");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .write_all(
                b"POST /slow HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let chunk = vec![b'z'; 8192];
        for _ in 0..48 {
            stream
                .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .unwrap();
            stream.write_all(&chunk).unwrap();
            stream.write_all(b"\r\n").unwrap();
        }
        stream.write_all(b"0\r\n\r\n").unwrap();
        read_until(&mut stream, &["slow:393216"], BOUND)
    });

    run_bounded("upload-slow", &source);
    let response = client.join().unwrap();
    assert!(
        response.contains("slow:393216"),
        "unexpected response:\n{response}"
    );
}

/// `bytes()` still collects a body that native delivered whole.
#[test]
fn request_bytes_collects_a_buffered_body() {
    let port = free_port();
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, async (req) => {{
  const body = await req.bytes();
  handled++;
  handledAt = Date.now();
  return new Response("bytes:" + body.length);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 2));
}}
console.log("engine-upload-bytes: done");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .write_all(b"POST /bytes HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello")
            .unwrap();
        read_until(&mut stream, &["bytes:5"], BOUND)
    });

    run_bounded("upload-bytes", &source);
    let response = client.join().unwrap();
    assert!(
        response.contains("bytes:5"),
        "unexpected response:\n{response}"
    );
}

/// A request that is both chunked and content-length is rejected before the
/// handler sees it (request smuggling).
#[test]
fn chunked_with_content_length_is_malformed() {
    let port = free_port();
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

const server = serve({{ host: "127.0.0.1", port: {port} }}, () => new Response("ran"));

const start = Date.now();
while (Date.now() - start < {reject_ms}) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
console.log("engine-upload-malformed: done");
"#,
        port = port,
        reject_ms = REJECT_WINDOW_MS,
    );
    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .write_all(
                b"POST /bad HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\nConnection: close\r\n\r\n0\r\n\r\n",
            )
            .unwrap();
        read_until(&mut stream, &["400"], BOUND)
    });

    run_bounded("upload-malformed", &source);
    let response = client.join().unwrap();
    assert!(
        response.contains("400") && !response.contains("ran"),
        "unexpected response:\n{response}"
    );
}

/// Responding without consuming an incomplete body cancels the stream and
/// closes the connection (HTTP/1.1 has no in-band body reset).
#[test]
fn responding_without_consuming_an_incomplete_body_closes() {
    let port = free_port();
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, () => {{
  handled++;
  handledAt = Date.now();
  return new Response("early");
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 2));
}}
console.log("engine-upload-abort: done");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .write_all(
                b"POST /upload HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1000\r\n\r\n0123456789",
            )
            .unwrap();
        read_until(&mut stream, &["early"], BOUND)
    });

    run_bounded("upload-abort", &source);
    let response = client.join().unwrap();
    assert!(
        response.contains("early"),
        "unexpected response:\n{response}"
    );
}

fn connect(port: u16) -> TcpStream {
    let start = Instant::now();
    loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)) {
            stream.set_read_timeout(Some(BOUND)).unwrap();
            return stream;
        }
        assert!(start.elapsed() < BOUND, "client connect failed");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// contracts.md §7: a `serve()` request body is handed to the JS handler as a
/// **borrowed view over the receive arena** (arena id 1), and the handler
/// responds — no copy on the recv path.
#[test]
fn serve_recv_body_is_a_borrowed_arena_view() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-recvview");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("recvview.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  handled++;
  handledAt = Date.now();
  const body = req.bodyBytes;
  if (!(body instanceof Uint8Array)) throw new Error("request body is not a Uint8Array");
  // The receive arena is registered first, so it is arena id 1.
  if (body.buffer !== globalThis.core.arena(1)) {{
    throw new Error("request body is not a view over the receive arena");
  }}
  const text = new TextDecoder().decode(body);
  if (text !== "view-me") throw new Error("request body = " + JSON.stringify(text));
  return new Response("got:" + body.length);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (handled !== 1) throw new Error("handler invocations = " + handled);
console.log("engine-recvview: ok");
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match TcpStream::connect(("127.0.0.1", port)) {
                Ok(mut stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_millis(100)))
                        .unwrap();
                    stream
                        .write_all(
                            b"POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 7\r\nConnection: close\r\n\r\nview-me",
                        )
                        .unwrap();
                    return read_until(&mut stream, &["got:7"], BOUND);
                }
                Err(_) if start.elapsed() < BOUND => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("recv-view module should run cleanly");

    let response = client.join().unwrap();
    assert!(
        response.contains("got:7"),
        "unexpected response:\n{response}"
    );
}
