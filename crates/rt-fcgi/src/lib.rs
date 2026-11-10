pub mod plugin;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

pub const OP: &str = "op_fcgi_request";

const VERSION: u8 = 1;
const BEGIN_REQUEST: u8 = 1;
const END_REQUEST: u8 = 3;
const PARAMS: u8 = 4;
const STDIN: u8 = 5;
const STDOUT: u8 = 6;
const STDERR: u8 = 7;
const HEADER_LEN: usize = 8;
const MAX_RECORD: usize = 65_535;
const MAX_OUTPUT: usize = 64 * 1024 * 1024;
const MAX_POOL: usize = 16;
const KEEP_CONN: u8 = 1;
/// An idle socket older than this is closed rather than reused.
const POOL_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct Request {
    pub socket: PathBuf,
    pub params: Vec<(String, String)>,
    pub stdin: Vec<u8>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct Response {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub app_status: u32,
    pub protocol_status: u8,
}

struct Pooled {
    stream: UnixStream,
    since: Instant,
}

static POOL: OnceLock<Mutex<HashMap<PathBuf, Vec<Pooled>>>> = OnceLock::new();

fn pool() -> &'static Mutex<HashMap<PathBuf, Vec<Pooled>>> {
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn take(socket: &Path) -> Option<UnixStream> {
    if !socket.exists() {
        forget(socket);
        return None;
    }
    let mut map = pool().lock().ok()?;
    let list = map.get_mut(socket)?;
    while let Some(pooled) = list.pop() {
        if pooled.since.elapsed() < POOL_TTL {
            return Some(pooled.stream);
        }
    }
    map.remove(socket);
    None
}

fn put(socket: &Path, stream: UnixStream) {
    if !socket.exists() {
        return;
    }
    let Ok(mut map) = pool().lock() else {
        return;
    };
    reap(&mut map, socket);
    let list = map.entry(socket.to_path_buf()).or_default();
    if list.len() < MAX_POOL {
        list.push(Pooled {
            stream,
            since: Instant::now(),
        });
    }
}

/// Drop every idle socket for `socket` past its TTL, and the path itself once
/// its list is empty. Dropping a `UnixStream` closes its descriptor.
fn reap(map: &mut HashMap<PathBuf, Vec<Pooled>>, socket: &Path) {
    let Some(list) = map.get_mut(socket) else {
        return;
    };
    list.retain(|pooled| pooled.since.elapsed() < POOL_TTL);
    if list.is_empty() {
        map.remove(socket);
    }
}

fn forget(socket: &Path) {
    if let Ok(mut map) = pool().lock() {
        map.remove(socket);
    }
}

pub async fn request(request: &Request) -> io::Result<Response> {
    let (mut stream, reused) = match take(&request.socket) {
        Some(stream) => (stream, true),
        None => (UnixStream::connect(&request.socket).await?, false),
    };
    let result = tokio::time::timeout(request.timeout, exchange(&mut stream, request)).await;
    match result {
        Ok(Ok(response)) => {
            put(&request.socket, stream);
            Ok(response)
        }
        Ok(Err(error)) if reused => retry(request, error).await,
        Ok(Err(error)) => Err(error),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "rt-fcgi: request timed out",
        )),
    }
}

async fn retry(request: &Request, stale: io::Error) -> io::Result<Response> {
    let mut stream = UnixStream::connect(&request.socket).await?;
    let result = tokio::time::timeout(request.timeout, exchange(&mut stream, request)).await;
    match result {
        Ok(Ok(response)) => {
            put(&request.socket, stream);
            Ok(response)
        }
        Ok(Err(error)) if error.kind() == io::ErrorKind::UnexpectedEof => Err(stale),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "rt-fcgi: request timed out",
        )),
    }
}

async fn exchange(stream: &mut UnixStream, request: &Request) -> io::Result<Response> {
    let id = 1;
    write_record(stream, BEGIN_REQUEST, id, &begin_body()).await?;
    write_params(stream, id, &request.params).await?;
    write_record(stream, PARAMS, id, &[]).await?;
    write_stdin(stream, id, &request.stdin).await?;
    read_response(stream, id).await
}

fn begin_body() -> [u8; 8] {
    [0, 1, KEEP_CONN, 0, 0, 0, 0, 0]
}

async fn write_params(
    stream: &mut UnixStream,
    id: u16,
    params: &[(String, String)],
) -> io::Result<()> {
    let mut block = Vec::new();
    for (name, value) in params {
        put_len(&mut block, name.len());
        put_len(&mut block, value.len());
        block.extend_from_slice(name.as_bytes());
        block.extend_from_slice(value.as_bytes());
    }
    for chunk in block.chunks(MAX_RECORD) {
        write_record(stream, PARAMS, id, chunk).await?;
    }
    Ok(())
}

fn put_len(out: &mut Vec<u8>, len: usize) {
    if len < 128 {
        out.push(len as u8);
    } else {
        out.extend_from_slice(&((len as u32) | 0x8000_0000).to_be_bytes());
    }
}

async fn write_stdin(stream: &mut UnixStream, id: u16, stdin: &[u8]) -> io::Result<()> {
    for chunk in stdin.chunks(MAX_RECORD) {
        write_record(stream, STDIN, id, chunk).await?;
    }
    write_record(stream, STDIN, id, &[]).await
}

async fn write_record(
    stream: &mut UnixStream,
    kind: u8,
    id: u16,
    content: &[u8],
) -> io::Result<()> {
    let mut record = Vec::with_capacity(HEADER_LEN + content.len());
    record.push(VERSION);
    record.push(kind);
    record.extend_from_slice(&id.to_be_bytes());
    record.extend_from_slice(&(content.len() as u16).to_be_bytes());
    record.push(0);
    record.push(0);
    record.extend_from_slice(content);
    stream.write_all(&record).await
}

async fn read_response(stream: &mut UnixStream, id: u16) -> io::Result<Response> {
    let mut response = Response::default();
    loop {
        let mut header = [0u8; HEADER_LEN];
        stream.read_exact(&mut header).await?;
        if header[0] != VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rt-fcgi: bad record version",
            ));
        }
        let kind = header[1];
        let record_id = u16::from_be_bytes([header[2], header[3]]);
        if record_id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rt-fcgi: unexpected request id",
            ));
        }
        let len = u16::from_be_bytes([header[4], header[5]]) as usize;
        let padding = header[6] as usize;
        let mut content = vec![0u8; len + padding];
        stream.read_exact(&mut content).await?;
        content.truncate(len);
        match kind {
            STDOUT => response.stdout.extend_from_slice(&content),
            STDERR => response.stderr.extend_from_slice(&content),
            END_REQUEST => {
                if content.len() < 5 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "rt-fcgi: short END_REQUEST",
                    ));
                }
                response.app_status =
                    u32::from_be_bytes([content[0], content[1], content[2], content[3]]);
                response.protocol_status = content[4];
                return Ok(response);
            }
            _ => {}
        }
        if response.stdout.len() + response.stderr.len() > MAX_OUTPUT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rt-fcgi: response too large",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use tokio::net::UnixListener;

    use super::*;

    #[tokio::test]
    async fn round_trips_against_a_fake_fastcgi_peer() {
        let path = std::env::temp_dir().join(format!(
            "rt-fcgi-{}-{}.sock",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos()
        ));
        let listener = UnixListener::bind(&path).expect("bind");
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            read_records(&mut stream).await;
            write_record(
                &mut stream,
                STDOUT,
                1,
                b"Status: 201 Created\r\nX-Test: yes\r\n\r\nhello",
            )
            .await
            .expect("stdout");
            write_record(&mut stream, END_REQUEST, 1, &[0, 0, 0, 0, 0, 0, 0, 0])
                .await
                .expect("end");
        });

        let message = Request {
            socket: path.clone(),
            params: vec![("REQUEST_METHOD".into(), "POST".into())],
            stdin: b"ping".to_vec(),
            timeout: Duration::from_secs(2),
        };
        let response = super::request(&message).await.expect("response");
        assert_eq!(response.app_status, 0);
        assert_eq!(response.protocol_status, 0);
        assert_eq!(
            response.stdout,
            b"Status: 201 Created\r\nX-Test: yes\r\n\r\nhello"
        );
        server.await.expect("server");
        let _ = std::fs::remove_file(path);
    }

    async fn read_records(stream: &mut UnixStream) {
        loop {
            let mut header = [0u8; HEADER_LEN];
            stream.read_exact(&mut header).await.expect("header");
            let kind = header[1];
            let len = u16::from_be_bytes([header[4], header[5]]) as usize;
            let padding = header[6] as usize;
            let mut content = vec![0u8; len + padding];
            stream.read_exact(&mut content).await.expect("content");
            if kind == STDIN && len == 0 {
                return;
            }
        }
    }
}
