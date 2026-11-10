use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use rt_core::Runtime;

use super::super::support::{free_port, read_until, repo_root, run_bounded, BOUND};

fn streaming_handler_source(port: u16, consume: bool) -> String {
    let consume_body = if consume { "await req.bytes()" } else { "" };
    format!(
        r#"
import {{ serve, Response }} from "rt:std";

const encode = (text) => new TextEncoder().encode(text)
const frames = () => new ReadableStream({{
  start(controller) {{
    controller.enqueue(encode("data: first\n\n"))
    controller.enqueue(encode("data: second\n\n"))
    controller.close()
  }},
}})

let handled = 0
let handledAt = 0
serve({{ host: "127.0.0.1", port: {port} }}, async (req) => {{
  handled += 1
  handledAt = Date.now()
  {consume_body}
  return new Response(frames(), {{
    status: 201,
    headers: {{ "content-type": "text/event-stream", "x-test": "yes" }},
  }})
}})

const start = Date.now()
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick()
  if (handled > 0 && Date.now() - handledAt > 250) break
  await new Promise((r) => setTimeout(r, 5))
}}
console.log("engine-stream-done")
"#,
        bound_ms = BOUND.as_millis(),
    )
}

fn run_streaming_response(tag: &str, consume: bool) -> String {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("entry.mjs");
    let port = free_port();
    std::fs::write(&entry, streaming_handler_source(port, consume)).unwrap();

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
                            b"POST /stream HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nhello",
                        )
                        .unwrap();
                    return read_until(
                        &mut stream,
                        &["data: second", "0\r\n\r\n"],
                        Duration::from_secs(5),
                    );
                }
                Err(_) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("stream client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("stream module should run cleanly");
    client.join().unwrap()
}

fn assert_chunked_stream(response: &str) {
    let lower = response.to_ascii_lowercase();
    assert!(
        response.starts_with("HTTP/1.1 201"),
        "missing response head:\n{response}"
    );
    assert!(
        lower.contains("transfer-encoding: chunked"),
        "not a chunked response:\n{response}"
    );
    assert!(
        response.contains("x-test: yes"),
        "missing custom header:\n{response}"
    );
    assert!(
        response.contains("data: first") && response.contains("data: second"),
        "streamed frames missing:\n{response}"
    );
}

/// A `ReadableStream` response after the handler consumed the request body still
/// gets its HTTP head, and the frames arrive chunked.
#[test]
fn streaming_response_after_consuming_the_request_body_has_a_head() {
    let response = run_streaming_response("stream-consume", true);
    assert_chunked_stream(&response);
}

/// The same streaming response without reading the request body also gets its
/// head (the failure was not specific to body consumption).
#[test]
fn streaming_response_without_consuming_the_request_body_has_a_head() {
    let response = run_streaming_response("stream-plain", false);
    assert_chunked_stream(&response);
}

/// A `fetch` over a slow chunked server: the first chunk is readable before the
/// server writes the second, and the body reassembles.
#[test]
fn fetch_streams_response_chunks_incrementally() {
    let port = free_port();
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n")
            .unwrap();
        stream.write_all(b"hello ").unwrap();
        stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        stream.write_all(b"world").unwrap();
    });

    let source = format!(
        r#"
import {{ fetch }} from "rt:std";

const res = await fetch("http://127.0.0.1:{port}/stream");
ok(res.status === 200, "status was " + res.status);
const reader = res.body.getReader();
const t0 = Date.now();
const first = await reader.read();
const latency = Date.now() - t0;
ok(!first.done, "first chunk should not be done");
const head = decode(first.value);
ok(head.includes("hello"), "first chunk: " + JSON.stringify(head));
ok(latency < 300, "first chunk waited for the slow write: " + latency);
if (first.value.release) first.value.release();
let rest = "";
for (;;) {{
  const {{ value, done }} = await reader.read();
  if (done) break;
  rest += decode(value);
  if (value.release) value.release();
}}
ok((head + rest).includes("hello world"), "reassembled: " + JSON.stringify(head + rest));
console.log("engine-fetch-stream: ok");
"#,
        port = port,
    );
    run_bounded("fetch-stream", &source);
    server.join().unwrap();
}

/// A live `EventSource`: frames are yielded as they arrive, before the server
/// has written the next one.
#[test]
fn event_source_yields_frames_live() {
    let port = free_port();
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n",
            )
            .unwrap();
        stream
            .write_all(b"1d\r\nevent: greeting\ndata: hello\n\n\r\n")
            .unwrap();
        stream.flush().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        stream
            .write_all(b"0b\r\ndata: bye\n\n\r\n0\r\n\r\n")
            .unwrap();
    });

    let source = format!(
        r#"
import {{ EventSource }} from "rt:net";

const source = new EventSource("http://127.0.0.1:{port}/events");
const received = [];
const t0 = Date.now();
for await (const event of source) {{
  received.push(event);
  if (received.length === 1) {{
    const latency = Date.now() - t0;
    ok(latency < 300, "first event waited for the slow frame: " + latency);
  }}
  if (received.length === 2) break;
}}
eq(received.length, 2, "event count");
eq(received[0].type, "greeting", "first type");
eq(received[0].data, "hello", "first data");
eq(received[1].data, "bye", "second data");
console.log("engine-event-source-live: ok");
"#,
        port = port,
    );
    run_bounded("event-source-live", &source);
    server.join().unwrap();
}

/// SSE end-to-end: a `sse(source)` response upgrades the connection to
/// `text/event-stream`, and changing the driving signal makes the tick emit a new
/// `data:` frame to the connected client.
#[test]
fn sse_streams_frames_to_a_connected_client() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-sse");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("sse.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, sse }} from "rt:std";
import {{ signal }} from "rt:signals";

const src = signal("hello");
const server = serve({{ host: "127.0.0.1", port: {port} }}, () => sse(src));

let sawConn = false;
let changed = false;
let changedAt = 0;
const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (!sawConn && server.connectionCount.value > 0) sawConn = true;
  if (sawConn && !changed) {{
    changed = true;
    src.value = "world";
    changedAt = Date.now();
  }}
  if (changed && Date.now() - changedAt > 300) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (!changed) throw new Error("no SSE connection was accepted");
console.log("engine-sse: ok");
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
                        .write_all(b"GET /events HTTP/1.1\r\nHost: localhost\r\n\r\n")
                        .unwrap();
                    return read_until(&mut stream, &["data: world"], Duration::from_secs(5));
                }
                Err(_) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("sse client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("sse module should run cleanly");

    let response = client.join().unwrap();
    assert!(
        response.contains("text/event-stream"),
        "not an event stream:\n{response}"
    );
    assert!(
        response.contains("data: world"),
        "streamed frame missing:\n{response}"
    );
}

/// Unix-domain `serve`: bind a Unix socket and round-trip a request.
#[test]
fn unix_domain_serve_round_trips() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-unix");
    std::fs::create_dir_all(&dir).unwrap();
    let sock = dir.join("srv.sock");
    let _ = std::fs::remove_file(&sock);
    let entry = dir.join("unix.mjs");

    let source = format!(
        r#"
import {{ serve, Response }} from "rt:std";

let handled = 0;
let handledAt = 0;
const server = serve({{ unix: {sock:?} }}, (req) => {{
  handled++;
  handledAt = Date.now();
  return new Response("unix:" + req.url);
}});

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handled > 0 && Date.now() - handledAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (handled !== 1) throw new Error("handler invocations = " + handled);
console.log("engine-unix: ok");
"#,
        sock = sock.to_str().unwrap(),
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let sock_path = sock.clone();
    let client = std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match UnixStream::connect(&sock_path) {
                Ok(mut stream) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    stream
                        .write_all(
                            b"GET /u HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
                        )
                        .unwrap();
                    return read_until(&mut stream, &["unix:/u"], Duration::from_secs(5));
                }
                Err(_) if start.elapsed() < Duration::from_secs(4) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("unix client connect failed: {error}"),
            }
        }
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("unix serve module should run cleanly");

    // Dropping the runtime drops its servers, which removes the socket file.
    drop(rt);

    let response = client.join().unwrap();
    assert!(
        response.contains("unix:/u"),
        "unexpected response:\n{response}"
    );
    assert!(!sock.exists(), "unix socket file was not cleaned up");
}
