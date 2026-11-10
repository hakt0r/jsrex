//! The CDP HTTP surface — just enough for `chrome://inspect` and DevTools to
//! discover the target. The routes and payload shapes match what the DevTools
//! frontend requests; `/json/list` is Node's alias for `/json`.

use std::io;

use deno_core::serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::Target;

const MAX_HEAD: usize = 16 * 1024;
const JSON: &str = "application/json; charset=UTF-8";
const TEXT: &str = "text/plain; charset=UTF-8";

pub async fn read_head(stream: &mut TcpStream) -> io::Result<Option<String>> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(None);
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = head_end(&buffer) {
            return Ok(Some(String::from_utf8_lossy(&buffer[..end]).into_owned()));
        }
        if buffer.len() > MAX_HEAD {
            return Ok(None);
        }
    }
}

fn head_end(buffer: &[u8]) -> Option<usize> {
    buffer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4)
}

pub struct Request {
    pub method: String,
    pub path: String,
    headers: Vec<(String, String)>,
}

impl Request {
    pub fn parse(head: &str) -> Option<Self> {
        let mut lines = head.split("\r\n");
        let mut request = lines.next()?.split(' ');
        let method = request.next()?.to_string();
        let path = request.next()?.split('?').next()?.to_string();
        let headers = lines
            .filter(|line| !line.is_empty())
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
            .collect();
        Some(Self {
            method,
            path,
            headers,
        })
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn is_upgrade(&self) -> bool {
        self.header("upgrade")
            .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
    }
}

pub async fn respond(mut stream: TcpStream, request: &Request, target: &Target) -> io::Result<()> {
    let (status, content_type, body) = match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/json") | ("GET", "/json/list") => ("200 OK", JSON, targets_json(target)),
        ("GET", "/json/version") => ("200 OK", JSON, version_json(target)),
        ("GET", "/json/protocol") => ("200 OK", JSON, "{}".to_string()),
        _ => ("404 Not Found", TEXT, "not found".to_string()),
    };
    write_response(&mut stream, status, content_type, &body).await
}

pub async fn write_status(stream: &mut TcpStream, status: &str) -> io::Result<()> {
    write_response(stream, status, TEXT, "").await
}

fn targets_json(target: &Target) -> String {
    let frontend = format!(
        "/devtools/inspector.html?ws={host}:{port}{path}",
        host = target.host,
        port = target.port,
        path = target.path
    );
    json!([{
        "description": "jsrex",
        "devtoolsFrontendUrl": frontend,
        "devtoolsFrontendUrlCompat": frontend,
        "id": target.id,
        "title": target.title,
        "type": "node",
        "url": target.url,
        "webSocketDebuggerUrl": target.ws_url,
    }])
    .to_string()
}

fn version_json(target: &Target) -> String {
    json!({
        "Browser": format!("jsrex/{}", env!("CARGO_PKG_VERSION")),
        "Protocol-Version": "1.3",
        "V8-Version": crate::V8_PIN.trim_start_matches('='),
        "webSocketDebuggerUrl": target.ws_url,
    })
    .to_string()
}

async fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n",
        len = body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}
