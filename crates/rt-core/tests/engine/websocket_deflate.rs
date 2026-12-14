//! The JS `serve()` surface declines `permessage-deflate` (short messages gain
//! nothing from per-frame compression) and round-trips frames uncompressed.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_core::Runtime;
use rt_net::{
    encode_frame, parse_frame_with, permessage_deflate, Frame, OP_CLOSE, OP_PING, OP_PONG, OP_TEXT,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls::{self as rs, pki_types::ServerName};
use tokio_rustls::TlsConnector;

use super::support::{free_port, js_string, repo_root, BOUND};

#[test]
fn serve_declines_permessage_deflate_and_round_trips_text() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-websocket-deflate");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("ws_deflate.mjs");
    let port = free_port();

    let source = format!(
        r#"
import {{ serve, upgrade, Response }} from "rt:std";

serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  const ws = upgrade(req);
  if (!ws) return new Response("not-a-websocket");
  echo(ws);
  return ws.response;
}});

let closedAt = 0;
async function echo(ws) {{
  for await (const frame of ws.frames()) {{
    if (frame.type === "text") await ws.send("echo:" + frame.data);
  }}
  closedAt = Date.now();
}}

const start = Date.now();
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (closedAt !== 0 && Date.now() - closedAt > 150) break;
  await new Promise((r) => setTimeout(r, 5));
}}
"#,
        port = port,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || {
        let mut stream = connect(port);
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let request = format!(
            "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Extensions: permessage-deflate\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();

        let head = read_handshake(&mut stream).to_ascii_lowercase();
        assert!(head.starts_with("http/1.1 101 "), "{head}");
        assert!(!head.contains("sec-websocket-extensions:"), "{head}");

        stream
            .write_all(&encode_frame(OP_TEXT, true, b"hello", Some([1, 2, 3, 4])))
            .unwrap();

        let mut buf = Vec::new();
        let frame = read_frame(&mut stream, &mut buf);
        assert_eq!(frame.opcode, OP_TEXT);
        assert!(!frame.rsv1, "the echo is not compressed");
        assert_eq!(frame.payload, b"echo:hello");

        stream
            .write_all(&encode_frame(
                OP_CLOSE,
                true,
                &1000u16.to_be_bytes(),
                Some([4, 3, 2, 1]),
            ))
            .unwrap();
        let close = read_frame(&mut stream, &mut buf);
        assert_eq!(close.opcode, OP_CLOSE);
        assert!(!close.rsv1, "close is never compressed");
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("websocket deflate module should run cleanly");
    client.join().unwrap();
}

/// Over the own TLS stack: an HTTPS `serve({ tls })` upgrades, the handshake
/// declines `permessage-deflate`, and a large text message round-trips plain.
#[test]
fn wss_declines_permessage_deflate_and_round_trips_text() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-websocket-deflate-wss");
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .unwrap();
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let certificate = certified.cert.der().clone();
    let port = free_port();

    let entry = dir.join("wss_deflate.mjs");
    let source = format!(
        r#"
import {{ serve, upgrade, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => {{
    const ws = upgrade(req);
    if (!ws) return new Response("not-a-websocket");
    echo(ws);
    return ws.response;
  }},
);

async function echo(ws) {{
  for await (const frame of ws.frames()) {{
    if (frame.type === "text") await ws.send("echo:" + frame.data);
  }}
}}
"#,
        port = port,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    std::fs::write(&entry, source).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(entry.to_str().unwrap());
    });

    let text = "jsrex permessage-deflate ".repeat(512);
    let expected = format!("echo:{text}");

    run_tls_client(port, certificate, text, expected);

    let _ = server_thread;
}

fn run_tls_client(
    port: u16,
    certificate: rs::pki_types::CertificateDer<'static>,
    text: String,
    expected: String,
) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        let mut roots = rs::RootCertStore::empty();
        roots.add(certificate).unwrap();
        let config = rs::ClientConfig::builder_with_provider(Arc::new(rs::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(config));

        let tcp = connect_async(port).await;
        let name = ServerName::try_from("localhost").unwrap();
        let mut tls = connector.connect(name, tcp).await.expect("tls handshake");

        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let request = format!(
            "GET /ws HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Extensions: {}\r\n\r\n",
            permessage_deflate::CLIENT_OFFER,
        );
        tls.write_all(request.as_bytes()).await.expect("send handshake");

        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = tls.read(&mut chunk).await.expect("read handshake");
            assert!(n > 0, "server closed during the handshake");
            buf.extend_from_slice(&chunk[..n]);
        }
        let end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
        buf.drain(..end);
        assert!(head.starts_with("http/1.1 101 "), "{head}");
        assert!(!head.contains("sec-websocket-extensions:"), "{head}");

        let mask = [1, 2, 3, 4];
        tls.write_all(&encode_frame(OP_TEXT, true, text.as_bytes(), Some(mask)))
            .await
            .expect("send text");

        let frame = read_tls_frame(&mut tls, &mut buf).await;
        assert_eq!(frame.opcode, OP_TEXT);
        assert!(!frame.rsv1, "the echo is not compressed");
        assert_eq!(frame.payload, expected.as_bytes());

        tls.write_all(&encode_frame(OP_PING, true, b"hi", Some(mask)))
            .await
            .expect("send ping");
        let pong = read_tls_frame(&mut tls, &mut buf).await;
        assert_eq!(pong.opcode, OP_PONG);
        assert!(!pong.rsv1, "pong is never compressed");
        assert_eq!(pong.payload, b"hi");

        tls.write_all(&encode_frame(OP_CLOSE, true, &1000u16.to_be_bytes(), Some(mask)))
            .await
            .expect("send close");
        let close = read_tls_frame(&mut tls, &mut buf).await;
        assert_eq!(close.opcode, OP_CLOSE);
        assert!(!close.rsv1, "close is never compressed");
    });
}

async fn connect_async(port: u16) -> tokio::net::TcpStream {
    let start = Instant::now();
    loop {
        match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
            Ok(stream) => return stream,
            Err(_error) if start.elapsed() < Duration::from_secs(4) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => panic!("client connect failed: {error}"),
        }
    }
}

async fn read_tls_frame(
    tls: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
    buf: &mut Vec<u8>,
) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut chunk = [0u8; 8192];
    loop {
        if let Some((frame, used)) =
            parse_frame_with(buf, false, false).expect("parse server frame")
        {
            buf.drain(..used);
            return frame;
        }
        assert!(
            Instant::now() < deadline,
            "timed out reading a server frame"
        );
        let n = tls.read(&mut chunk).await.expect("read");
        assert!(n > 0, "server closed before sending a frame");
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn connect(port: u16) -> TcpStream {
    let start = Instant::now();
    loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => return stream,
            Err(_) if start.elapsed() < Duration::from_secs(4) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("client connect failed: {error}"),
        }
    }
}

fn read_handshake(stream: &mut TcpStream) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        assert!(Instant::now() < deadline, "timed out reading the handshake");
        let n = stream.read(&mut chunk).expect("read handshake");
        assert!(n > 0, "server closed during the handshake");
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn read_frame(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut chunk = [0u8; 4096];
    loop {
        if let Some((frame, used)) =
            parse_frame_with(buf, false, false).expect("parse server frame")
        {
            buf.drain(..used);
            return frame;
        }
        assert!(
            Instant::now() < deadline,
            "timed out reading a server frame"
        );
        let n = stream.read(&mut chunk).expect("read");
        assert!(n > 0, "server closed before sending a frame");
        buf.extend_from_slice(&chunk[..n]);
    }
}
