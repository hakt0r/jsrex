//! Track D tests: zero-copy parse units, arena round-trips on the ring.

use std::future::Future;
use std::io::Read;
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::http::{Request, Response};
use crate::sse::SseSource;

mod client;
mod loopback;
mod pool;
mod udp;
mod unix;
mod unix_raw;
mod unit;
mod ws;
mod ws_deflate;

/// Run a future inside a current-thread Tokio runtime with IO + time enabled
/// (required by `rt-ring`'s `AsyncFd`).
fn run<F: Future>(f: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime");
    rt.block_on(f)
}

fn temp_path(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("jsrex-net-{}-{tag}-{nanos}", std::process::id()))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn count_occurrences(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return 0;
    }
    haystack
        .windows(needle.len())
        .filter(|w| *w == needle)
        .count()
}

fn header_content_length(head: &[u8]) -> usize {
    let text = String::from_utf8_lossy(head);
    for line in text.split("\r\n") {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                return value.trim().parse().unwrap_or(0);
            }
        }
    }
    0
}

/// A strict response reader: errors if the peer closes before a full response.
fn try_read_response(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            let need = pos + 4 + header_content_length(&buf[..pos]);
            if buf.len() >= need {
                return Ok(buf);
            }
        }
        let n = stream.read(&mut tmp)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "server closed before a full response",
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

/// Read a full HTTP/1.1 response (headers + `Content-Length` body).
fn read_response(stream: &mut TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            let need = pos + 4 + header_content_length(&buf[..pos]);
            if buf.len() >= need {
                return buf;
            }
        }
        let n = stream.read(&mut tmp).expect("read response");
        if n == 0 {
            return buf;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

fn ok_handler(_req: &Request<'_>) -> Response {
    Response::text("ok")
}

fn hello_handler(req: &Request<'_>) -> Response {
    Response::with_body(200, format!("hello {}", req.path()))
}

fn pong_handler(_req: &Request<'_>) -> Response {
    Response::text("pong")
}

fn echo_body_handler(req: &Request<'_>) -> Response {
    Response::with_body(200, req.body().to_vec())
}

fn unix_handler(_req: &Request<'_>) -> Response {
    Response::with_body(200, "unix-ok")
}

fn pool_handler_a(_req: &Request<'_>) -> Response {
    Response::with_body(200, "A")
}

fn pool_handler_b(_req: &Request<'_>) -> Response {
    Response::with_body(200, "B")
}

struct SseHandler {
    source: SseSource,
}

impl crate::Handler for SseHandler {
    fn handle(&mut self, _req: &Request<'_>) -> Response {
        Response::sse(self.source)
    }
}
