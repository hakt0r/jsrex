//! A minimal HTTP/1.1 client over `std::net::TcpStream` (no new dependencies).
//!
//! The harness talks to real `jsrex` processes, so it only needs status lines,
//! headers and a small JSON body. `Connection: close` keeps every exchange
//! single-shot; the reader still honours `content-length` and chunked bodies so
//! it never depends on the peer closing the socket.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

pub struct Reply {
    pub status: u16,
    pub body: String,
}

pub fn get(port: u16, path: &str, timeout: Duration) -> io::Result<Reply> {
    request(port, "GET", path, &[], timeout)
}

pub fn post(port: u16, path: &str, body: &[u8], timeout: Duration) -> io::Result<Reply> {
    request(port, "POST", path, body, timeout)
}

pub fn request(
    port: u16,
    method: &str,
    path: &str,
    body: &[u8],
    timeout: Duration,
) -> io::Result<Reply> {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\nconnection: close\r\ncontent-length: {}\r\ncontent-type: application/octet-stream\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    parse(&read_response(&mut stream)?)
}

/// The value of a top-level JSON field, unquoted, or `None` for `null`/absent.
pub fn field(body: &str, key: &str) -> Option<String> {
    raw_field(body, key)
        .filter(|value| *value != "null")
        .map(str::to_string)
}

pub fn number(body: &str, key: &str) -> Option<u64> {
    field(body, key)?.parse().ok()
}

fn raw_field<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let rest = &body[body.find(&needle)? + needle.len()..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let mut escaped = false;
        for (index, character) in quoted.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if character == '\\' {
                escaped = true;
            } else if character == '"' {
                return Some(&quoted[..index]);
            }
        }
        return None;
    }
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    Some(rest[..end].trim())
}

fn read_response(stream: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    while find(&raw, b"\r\n\r\n").is_none() {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(raw);
        }
        raw.extend_from_slice(&chunk[..read]);
    }
    let end = find(&raw, b"\r\n\r\n").unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
    let body_start = end + 4;
    let chunked = head.contains("transfer-encoding: chunked");
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok());
    match length {
        Some(length) => {
            while raw.len() < body_start + length {
                let read = stream.read(&mut chunk)?;
                if read == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..read]);
            }
        }
        None if !chunked => {}
        None => loop {
            let read = stream.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..read]);
        },
    }
    Ok(raw)
}

fn parse(raw: &[u8]) -> io::Result<Reply> {
    let end = find(raw, b"\r\n\r\n")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no header terminator"))?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no status line"))?;
    let mut body = raw[end + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = decode_chunked(&body);
    }
    Ok(Reply {
        status,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn decode_chunked(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let Some(line_end) = find(&bytes[at..], b"\r\n") else {
            break;
        };
        let line = String::from_utf8_lossy(&bytes[at..at + line_end]);
        let size =
            usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        at += line_end + 2;
        if size == 0 {
            break;
        }
        let end = (at + size).min(bytes.len());
        out.extend_from_slice(&bytes[at..end]);
        at = end + 2;
    }
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
