use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_core::Runtime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::rustls::{
    self as rs,
    pki_types::{CertificateDer, ServerName},
    ClientConfig, RootCertStore,
};
use tokio_rustls::TlsConnector;

use super::support::{free_port, js_string, repo_root};

/// A self-signed cert valid for `localhost` and `127.0.0.1`: (cert PEM, key PEM,
/// DER for a root store).
fn cert_with_der() -> (String, String, Vec<u8>) {
    let c =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .expect("generate cert");
    (
        c.cert.pem(),
        c.signing_key.serialize_pem(),
        c.cert.der().as_ref().to_vec(),
    )
}

fn client_config(der: &[u8], alpn: &[&[u8]]) -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(der.to_vec()))
        .expect("add root");
    let mut cfg =
        ClientConfig::builder_with_provider(Arc::new(rs::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Arc::new(cfg)
}

/// A blocking HTTP/1.1 `GET` over TLS, via tokio + tokio-rustls.
fn h1_get(addr: SocketAddr, name: &str, der: &[u8], path: &str) -> String {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let connector = TlsConnector::from(client_config(der, &[b"http/1.1"]));
            let tcp = match tokio::net::TcpStream::connect(addr).await {
                Ok(t) => t,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
                Err(e) => panic!("h1 connect: {e}"),
            };
            let sn = ServerName::try_from(name.to_string()).unwrap();
            let mut tls = match connector.connect(sn, tcp).await {
                Ok(t) => t,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
                Err(e) => panic!("h1 handshake: {e}"),
            };
            tls.write_all(format!("GET {path} HTTP/1.1\r\nHost: {name}\r\n\r\n").as_bytes())
                .await
                .unwrap();
            let mut out = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                match tokio::time::timeout(Duration::from_millis(500), tls.read(&mut buf)).await {
                    Ok(Ok(0)) => break,
                    Ok(Ok(n)) => {
                        out.extend_from_slice(&buf[..n]);
                        if String::from_utf8_lossy(&out).contains("h:GET") {
                            break;
                        }
                    }
                    Ok(Err(_)) => break,
                    Err(_) => break,
                }
            }
            if out.is_empty() {
                if Instant::now() < deadline {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
                panic!("h1: no response");
            }
            return String::from_utf8_lossy(&out).into_owned();
        }
    })
}

/// An HTTP/2 `GET` through the runtime's own `fetch` client on a fresh reactor.
///
/// The client config offers **only** `h2`, so a completed handshake proves the
/// server negotiated ALPN `h2`; a `200` then proves the in-house HTTP/2 server
/// answered the request — no external `h2` crate involved.
fn h2_get(addr: SocketAddr, name: &str, der: &[u8], path: &str) -> (u16, Vec<u8>) {
    let config = client_config(der, &[b"h2"]);
    let url = format!("https://{name}:{}{path}", addr.port());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let reactor = Arc::new(rt_ring::Reactor::new(256).unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let request = rt_net::FetchRequest::get(url.clone());
            match rt_http::client::fetch_with_config(&reactor, &request, config.clone()).await {
                Ok(response) => return (response.status, response.body_bytes(&reactor)),
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(e) => panic!("h2 fetch: {e}"),
            }
        }
    })
}

/// Track K ALPN + HTTP/2 end to end: one jsrex `serve()` answers an HTTP/1.1
/// client (external tokio-rustls) and an HTTP/2 client (our own `fetch` over
/// ALPN `h2`) with the same handler.
#[test]
fn serve_answers_http1_and_http2() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-h2");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let (cert, key, der) = cert_with_der();

    let server_entry = dir.join("h2_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => new Response("h:" + req.method + ":" + req.url),
);
"#,
        port = port,
        cert = js_string(&cert),
        key = js_string(&key),
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let addr = SocketAddr::from(([127, 0, 0, 1], port));

    let h1 = h1_get(addr, "127.0.0.1", &der, "/one");
    assert!(h1.contains("h:GET:/one"), "h1 response: {h1}");

    let (status, body) = h2_get(addr, "127.0.0.1", &der, "/two");
    assert_eq!(status, 200, "h2 status");
    assert_eq!(
        body,
        b"h:GET:/two",
        "h2 body: {:?}",
        String::from_utf8_lossy(&body)
    );

    let _ = server_thread;
}

const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const FRAME_HEADERS: u8 = 0x1;
const FRAME_DATA: u8 = 0x0;
const FRAME_SETTINGS: u8 = 0x4;
const FLAG_END_STREAM: u8 = 0x1;
const FLAG_END_HEADERS: u8 = 0x4;

/// `POST https://…/`: static-table `:method POST`, `:scheme https`, `:path /`.
const POST_BLOCK: &[u8] = &[0x83, 0x87, 0x84];
/// A literal-without-indexing `x-checksum: abc` trailer.
const TRAILER_BLOCK: &[u8] = &[
    0x00, 10, b'x', b'-', b'c', b'h', b'e', b'c', b'k', b's', b'u', b'm', 3, b'a', b'b', b'c',
];

async fn write_frame<W: AsyncWriteExt + Unpin>(
    io: &mut W,
    kind: u8,
    flags: u8,
    stream_id: u32,
    payload: &[u8],
) {
    let len = payload.len() as u32;
    let mut head = [0u8; 9];
    head[0] = (len >> 16) as u8;
    head[1] = (len >> 8) as u8;
    head[2] = len as u8;
    head[3] = kind;
    head[4] = flags;
    head[5..].copy_from_slice(&(stream_id & 0x7fff_ffff).to_be_bytes());
    io.write_all(&head).await.unwrap();
    io.write_all(payload).await.unwrap();
}

async fn read_frame<R: AsyncReadExt + Unpin>(io: &mut R) -> (u8, u8, u32, Vec<u8>) {
    let mut head = [0u8; 9];
    io.read_exact(&mut head).await.unwrap();
    let len = ((head[0] as usize) << 16) | ((head[1] as usize) << 8) | head[2] as usize;
    let mut payload = vec![0u8; len];
    io.read_exact(&mut payload).await.unwrap();
    let stream = u32::from_be_bytes([head[5] & 0x7f, head[6], head[7], head[8]]);
    (head[3], head[4], stream, payload)
}

/// A raw HTTP/2 client: HEADERS, DATA, then a trailing HEADERS block on stream 1.
fn h2_post_with_trailers(addr: SocketAddr, name: &str, der: &[u8]) -> Vec<u8> {
    let config = client_config(der, &[b"h2"]);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async move {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut tls = loop {
            let connector = TlsConnector::from(config.clone());
            let tcp = match tokio::net::TcpStream::connect(addr).await {
                Ok(t) => t,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
                Err(e) => panic!("h2 raw connect: {e}"),
            };
            let sn = ServerName::try_from(name.to_string()).unwrap();
            match connector.connect(sn, tcp).await {
                Ok(t) => break t,
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(e) => panic!("h2 raw handshake: {e}"),
            }
        };
        tls.write_all(H2_PREFACE).await.unwrap();
        write_frame(&mut tls, FRAME_SETTINGS, 0, 0, &[]).await;
        write_frame(&mut tls, FRAME_HEADERS, FLAG_END_HEADERS, 1, POST_BLOCK).await;
        write_frame(&mut tls, FRAME_DATA, 0, 1, b"hello").await;
        write_frame(
            &mut tls,
            FRAME_HEADERS,
            FLAG_END_STREAM | FLAG_END_HEADERS,
            1,
            TRAILER_BLOCK,
        )
        .await;
        tls.flush().await.unwrap();
        loop {
            let (kind, flags, stream, payload) = read_frame(&mut tls).await;
            if kind == FRAME_DATA && stream == 1 && flags & FLAG_END_STREAM != 0 {
                return payload;
            }
        }
    })
}

/// Request trailers reach the JS handler as `request.trailers`, without leaking
/// into `request.headers`.
#[test]
fn serve_surfaces_http2_request_trailers_to_the_handler() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-h2-trailers");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let (cert, key, der) = cert_with_der();

    let server_entry = dir.join("h2_trailers.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => {{
    const trailer = req.trailers.get("x-checksum") ?? "none"
    const header = req.headers.get("x-checksum") ?? "none"
    return new Response("t:" + trailer + "|h:" + header + "|m:" + req.method + "|u:" + req.url)
  }},
);
"#,
        port = port,
        cert = js_string(&cert),
        key = js_string(&key),
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let body = h2_post_with_trailers(addr, "127.0.0.1", &der);
    assert_eq!(
        body,
        b"t:abc|h:none|m:POST|u:/",
        "h2 trailers body: {:?}",
        String::from_utf8_lossy(&body)
    );

    let _ = server_thread;
}
