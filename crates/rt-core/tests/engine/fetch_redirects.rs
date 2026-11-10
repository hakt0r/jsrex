use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flate2::write::GzEncoder;
use flate2::Compression;

use super::support::{free_port, run_bounded};

#[derive(Clone, Debug)]
struct Recorded {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn path(&self) -> &str {
        self.path.split('?').next().unwrap_or(&self.path)
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn text(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    fn redirect(status: u16, location: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("location".to_string(), location.into())],
            body: Vec::new(),
        }
    }

    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
}

fn spawn_server<F>(port: u16, handler: F) -> Arc<Mutex<Vec<Recorded>>>
where
    F: Fn(&Recorded) -> Reply + Send + Sync + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("bind test server");
    let records = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&records);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
            let Some(request) = read_request(&mut stream) else {
                continue;
            };
            sink.lock().unwrap().push(request.clone());
            let reply = handler(&request);
            write_response(&mut stream, reply);
        }
    });
    records
}

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(position) = head_end(&buf) {
            break position;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next()?.split_whitespace();
    let method = request_line.next()?.to_string();
    let path = request_line.next()?.to_string();
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    Some(Recorded {
        method,
        path,
        headers,
        body,
    })
}

fn head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|position| position + 4)
}

fn write_response(stream: &mut TcpStream, reply: Reply) {
    let mut out = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.status,
        reason(reply.status),
        reply.body.len()
    );
    for (name, value) in reply.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.write_all(&reply.body);
    let _ = stream.flush();
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        303 => "See Other",
        307 => "Temporary Redirect",
        _ => "Error",
    }
}

fn gzip(body: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(body).expect("gzip write");
    encoder.finish().expect("gzip finish")
}

#[test]
fn fetch_follows_redirects_and_reports_the_final_url() {
    let port = free_port();
    spawn_server(port, |request| match request.path() {
        "/start" => Reply::redirect(302, "/final"),
        "/final" => Reply::text(200, "final-body"),
        _ => Reply::text(404, "missing"),
    });
    let client = r#"
const res = await fetch("http://127.0.0.1:__PORT__/start")
const text = await res.text()
eq(res.status, 200, 'status')
eq(text, 'final-body', 'body')
eq(res.url, "http://127.0.0.1:__PORT__/final", 'url')
eq(res.redirected, true, 'redirected')
"#
    .replace("__PORT__", &port.to_string());
    run_bounded("fetch-redirect-follow", &client);
}

#[test]
fn fetch_manual_and_error_redirect_modes_do_not_follow() {
    let port = free_port();
    spawn_server(port, |request| match request.path() {
        "/manual" => Reply::redirect(302, "/final"),
        "/error" => Reply::redirect(302, "/final"),
        "/final" => Reply::text(200, "final-body"),
        _ => Reply::text(404, "missing"),
    });
    let client = r#"
const manual = await fetch("http://127.0.0.1:__PORT__/manual", { redirect: 'manual' })
eq(manual.status, 302, 'manual status')
eq(manual.headers.get('location'), '/final', 'manual location')
eq(manual.redirected, false, 'manual is not redirected')
const failure = await rejection(fetch("http://127.0.0.1:__PORT__/error", { redirect: 'error' }))
ok(failure instanceof TypeError, 'error mode rejects with TypeError: ' + failure)
ok(failure instanceof Error, 'error mode rejects with an Error value')
"#
    .replace("__PORT__", &port.to_string());
    run_bounded("fetch-redirect-modes", &client);
}

#[test]
fn fetch_redirect_rewrites_and_preserves_methods() {
    let port = free_port();
    spawn_server(port, |request| match request.path() {
        "/to-get" => Reply::redirect(303, "/echo"),
        "/preserve" => Reply::redirect(307, "/echo"),
        "/echo" => Reply::text(
            200,
            format!(
                "{}:{}",
                request.method,
                String::from_utf8_lossy(&request.body)
            ),
        ),
        _ => Reply::text(404, "missing"),
    });
    let client = r#"
const rewritten = await fetch("http://127.0.0.1:__PORT__/to-get", { method: 'POST', body: 'payload' })
eq(await rewritten.text(), 'GET:', '303 rewrites POST to GET without a body')
const preserved = await fetch("http://127.0.0.1:__PORT__/preserve", { method: 'POST', body: 'payload' })
eq(await preserved.text(), 'POST:payload', '307 preserves the method and body')
"#
    .replace("__PORT__", &port.to_string());
    run_bounded("fetch-redirect-methods", &client);
}

#[test]
fn fetch_cross_origin_redirect_drops_credentials() {
    let target_port = free_port();
    let target = spawn_server(target_port, |_| Reply::text(200, "cross-origin"));
    let source_port = free_port();
    let location = format!("http://127.0.0.1:{target_port}/target");
    let source = spawn_server(source_port, move |_| Reply::redirect(302, location.clone()));
    let client = r#"
const res = await fetch("http://127.0.0.1:__PORT__/cross", {
  headers: { authorization: 'Bearer secret', cookie: 'sid=1' },
})
eq(await res.text(), 'cross-origin', 'body')
eq(res.redirected, true, 'redirected')
"#
    .replace("__PORT__", &source_port.to_string());
    run_bounded("fetch-redirect-credentials", &client);

    let source_records = source.lock().unwrap();
    let first = source_records
        .iter()
        .find(|request| request.path() == "/cross")
        .expect("source request recorded");
    assert_eq!(first.header("authorization"), Some("Bearer secret"));
    let target_records = target.lock().unwrap();
    let redirected = target_records
        .iter()
        .find(|request| request.path() == "/target")
        .expect("target request recorded");
    assert!(
        redirected.header("authorization").is_none(),
        "authorization must be dropped"
    );
    assert!(
        redirected.header("cookie").is_none(),
        "cookie must be dropped"
    );
}

#[test]
fn fetch_decodes_gzip_bodies_for_text_and_streaming() {
    let port = free_port();
    let compressed = gzip(b"hello gzip");
    let records = spawn_server(port, move |_| {
        Reply::text(200, compressed.clone()).header("content-encoding", "gzip")
    });
    let client = r#"
const res = await fetch("http://127.0.0.1:__PORT__/gzip")
eq(res.headers.get('content-encoding'), 'gzip', 'headers stay as received')
eq(await res.text(), 'hello gzip', 'text is decoded')
const streamed = await fetch("http://127.0.0.1:__PORT__/gzip")
let text = ''
for await (const chunk of streamed.body) text += decode(chunk)
eq(text, 'hello gzip', 'async iteration is decoded')
await fetch("http://127.0.0.1:__PORT__/gzip", { headers: { 'accept-encoding': 'identity' } })
"#
    .replace("__PORT__", &port.to_string());
    run_bounded("fetch-gzip", &client);
    let records = records.lock().unwrap();
    assert_eq!(records[0].header("accept-encoding"), Some("gzip, deflate"));
    assert_eq!(records[1].header("accept-encoding"), Some("gzip, deflate"));
    assert_eq!(records[2].header("accept-encoding"), Some("identity"));
}

#[test]
fn fetch_malformed_gzip_rejects_the_body_read() {
    let port = free_port();
    spawn_server(port, |_| {
        Reply::text(200, "not gzip").header("content-encoding", "gzip")
    });
    let client = r#"
const res = await fetch("http://127.0.0.1:__PORT__/gzip")
const failure = await rejection(res.text())
ok(failure instanceof Error, 'malformed gzip rejects the read: ' + failure)
"#
    .replace("__PORT__", &port.to_string());
    run_bounded("fetch-gzip-malformed", &client);
}

#[test]
fn fetch_redirect_loop_stops_at_the_twenty_hop_cap() {
    let port = free_port();
    let records = spawn_server(port, |_| Reply::redirect(302, "/loop"));
    let client = r#"
const failure = await rejection(fetch("http://127.0.0.1:__PORT__/loop"))
ok(failure instanceof TypeError, 'loop rejects with TypeError: ' + failure)
ok(/too many redirects/.test(failure.message), 'message = ' + failure.message)
"#
    .replace("__PORT__", &port.to_string());
    run_bounded("fetch-redirect-loop", &client);
    assert_eq!(
        records.lock().unwrap().len(),
        21,
        "twenty followed hops plus the failing one"
    );
}
