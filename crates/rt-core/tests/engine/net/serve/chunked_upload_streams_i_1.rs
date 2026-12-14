use super::*;

/// A chunked upload larger than the native request buffer streams into the JS
/// handler chunk by chunk — it is never materialized as one buffer.
#[test]
pub(crate) fn chunked_upload_streams_into_the_js_handler() {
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
pub(crate) fn content_length_upload_streams_into_the_js_handler() {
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
pub(crate) fn slow_request_consumer_resumes_after_backpressure() {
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
pub(crate) fn request_bytes_collects_a_buffered_body() {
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
pub(crate) fn chunked_with_content_length_is_malformed() {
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
pub(crate) fn responding_without_consuming_an_incomplete_body_closes() {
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


pub(crate) fn connect(port: u16) -> TcpStream {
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
