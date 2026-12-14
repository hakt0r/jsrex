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

mod chunked_upload_streams_i_1;
mod serve_recv_body_is_a_bor_2;
