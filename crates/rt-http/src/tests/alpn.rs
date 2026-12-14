use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::server::ServeConfig;

use super::{run, serve_probe, test_identity};

/// A client config trusting `pems`, advertising the given ALPN protocols.
fn client_config_with_alpn(pems: &[&str], alpn: &[&[u8]]) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    for pem in pems {
        for cert in rustls_pemfile::certs(&mut pem.as_bytes()) {
            roots.add(cert.expect("cert")).expect("add root");
        }
    }
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Arc::new(cfg)
}

/// Connect with the given ALPN offer and return the negotiated protocol.
async fn negotiate_alpn(
    addr: SocketAddr,
    name: &str,
    ca_pem: &str,
    alpn: &[&[u8]],
) -> Option<Vec<u8>> {
    let connector = tokio_rustls::TlsConnector::from(client_config_with_alpn(&[ca_pem], alpn));
    let tcp = tokio::net::TcpStream::connect(addr).await.ok()?;
    let sn = tokio_rustls::rustls::pki_types::ServerName::try_from(name.to_string()).ok()?;
    let tls = connector.connect(sn, tcp).await.ok()?;
    let (_io, session) = tls.get_ref();
    session.alpn_protocol().map(|p| p.to_vec())
}

#[test]
fn alpn_selects_h2_or_http11() {
    let (cert, key) = test_identity();
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = serve_probe(
        ServeConfig::on_port(0).tls(cert.clone(), key.clone()),
        Arc::clone(&stop),
    );

    let h2 = run(negotiate_alpn(addr, "localhost", &cert, &[b"h2"]));
    assert_eq!(
        h2.as_deref(),
        Some(b"h2".as_ref()),
        "h2 offered ⇒ h2 selected"
    );

    let h11 = run(negotiate_alpn(addr, "localhost", &cert, &[b"http/1.1"]));
    assert_eq!(h11.as_deref(), Some(b"http/1.1".as_ref()));

    // Both offered: the server prefers h2.
    let both = run(negotiate_alpn(
        addr,
        "localhost",
        &cert,
        &[b"http/1.1", b"h2"],
    ));
    assert_eq!(both.as_deref(), Some(b"h2".as_ref()), "server prefers h2");

    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
}

/// The 9-byte HTTP/2 frame header (RFC 9113 §4.1).
const FRAME_HEADER_LEN: usize = 9;
/// HEADERS frame type.
const FRAME_HEADERS: u8 = 0x1;
/// DATA frame type.
const FRAME_DATA: u8 = 0x0;
/// END_STREAM flag.
const FLAG_END_STREAM: u8 = 0x1;

/// A frozen prior-knowledge HTTP/2 exchange (RFC 9113 §3.4, §4.3; RFC 7541 §6.2):
/// the client connection preface, an empty SETTINGS frame and one HEADERS frame
/// carrying a `GET /hello` on stream 1. Committed as bytes so the round-trip is
/// driven without our own client — the server's framing and HPACK decode are
/// exercised against a fixed on-the-wire request, and the response is decoded
/// with the third-party `httlib-hpack` (never our own client).
const H2_REQUEST: &[u8] = &[
    // The client connection preface: "PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".
    b'P', b'R', b'I', b' ', b'*', b' ', b'H', b'T', b'T', b'P', b'/', b'2', b'.', b'0', b'\r',
    b'\n', b'\r', b'\n', b'S', b'M', b'\r', b'\n', b'\r', b'\n',
    // SETTINGS (empty payload), stream 0.
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00,
    // HEADERS, END_STREAM | END_HEADERS, stream 1; 21-byte HPACK block follows.
    0x00, 0x00, 0x15, 0x01, 0x05, 0x00, 0x00, 0x00, 0x01,
    // `:method GET` — static-table index 2, indexed field.
    0x82, // `:scheme https` — static-table index 7, indexed field.
    0x87, // `:authority "localhost"` — literal without indexing, name index 1.
    0x01, 0x09, b'l', b'o', b'c', b'a', b'l', b'h', b'o', b's', b't',
    // `:path "/hello"` — literal without indexing, name index 4.
    0x04, 0x06, b'/', b'h', b'e', b'l', b'l', b'o',
];

/// One `h2`-only ALPN round-trip: connect, require the server to select `h2`,
/// send [`H2_REQUEST`], and decode the response.
fn round_trip(addr: SocketAddr, ca_pem: &str) -> Result<(u16, Vec<u8>), String> {
    run(async {
        let connector =
            tokio_rustls::TlsConnector::from(client_config_with_alpn(&[ca_pem], &[b"h2"]));
        let tcp = tokio::net::TcpStream::connect(addr)
            .await
            .map_err(|e| e.to_string())?;
        let sn = tokio_rustls::rustls::pki_types::ServerName::try_from("localhost")
            .map_err(|e| e.to_string())?;
        let mut tls = connector
            .connect(sn, tcp)
            .await
            .map_err(|e| e.to_string())?;
        let alpn = tls
            .get_ref()
            .1
            .alpn_protocol()
            .map(|p| p.to_vec())
            .unwrap_or_default();
        if alpn.as_slice() != b"h2" {
            return Err(format!("ALPN was {alpn:?}, not h2"));
        }
        tls.write_all(H2_REQUEST).await.map_err(|e| e.to_string())?;
        tls.flush().await.map_err(|e| e.to_string())?;
        read_h2_response(&mut tls).await
    })
}

/// Read frames until the DATA frame that ends stream 1, returning `(:status,
/// body)`. The response is tiny, so HEADERS arrive in one frame (no
/// CONTINUATION) and are decoded with `httlib-hpack`.
async fn read_h2_response(
    io: &mut tokio_rustls::client::TlsStream<tokio::net::TcpStream>,
) -> Result<(u16, Vec<u8>), String> {
    let mut buf: Vec<u8> = Vec::new();
    let mut pos = 0usize;
    let mut status: Option<u16> = None;
    let mut body: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        while buf.len() - pos >= FRAME_HEADER_LEN {
            let len = ((buf[pos] as usize) << 16)
                | ((buf[pos + 1] as usize) << 8)
                | buf[pos + 2] as usize;
            if buf.len() - pos < FRAME_HEADER_LEN + len {
                break;
            }
            let kind = buf[pos + 3];
            let flags = buf[pos + 4];
            let stream = u32::from_be_bytes([
                buf[pos + 5] & 0x7f,
                buf[pos + 6],
                buf[pos + 7],
                buf[pos + 8],
            ]);
            let payload = &buf[pos + FRAME_HEADER_LEN..pos + FRAME_HEADER_LEN + len];
            if stream == 1 && kind == FRAME_HEADERS {
                status = Some(decode_status(payload)?);
            }
            if stream == 1 && kind == FRAME_DATA {
                body.extend_from_slice(payload);
                if flags & FLAG_END_STREAM != 0 {
                    return Ok((status.ok_or("response had no :status")?, body));
                }
            }
            pos += FRAME_HEADER_LEN + len;
        }
        match tokio::time::timeout(Duration::from_secs(5), io.read(&mut chunk)).await {
            Ok(Ok(0)) => return Err("server closed before the response completed".into()),
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => return Err("timed out reading the HTTP/2 response".into()),
        }
    }
}

/// Decode an HPACK field block with `httlib-hpack` and return `:status`.
fn decode_status(block: &[u8]) -> Result<u16, String> {
    let mut decoder = httlib_hpack::Decoder::with_dynamic_size(4096);
    let mut buf = block.to_vec();
    let mut fields = Vec::new();
    decoder
        .decode(&mut buf, &mut fields)
        .map_err(|e| e.to_string())?;
    for (name, value, _) in fields {
        if name == b":status" {
            return String::from_utf8_lossy(&value)
                .parse::<u16>()
                .map_err(|e| e.to_string());
        }
    }
    Err("response had no :status".into())
}

#[test]
fn http2_request_round_trips() {
    let (cert, key) = test_identity();
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = serve_probe(
        ServeConfig::on_port(0).tls(cert.clone(), key.clone()),
        Arc::clone(&stop),
    );

    let (status, body) = round_trip(addr, &cert).expect("h2 request should succeed");
    assert_eq!(status, 200);
    assert_eq!(body, b"ok", "body: {:?}", String::from_utf8_lossy(&body));

    // A second exchange on a fresh connection also works.
    let (status2, _) = round_trip(addr, &cert).expect("second h2 request");
    assert_eq!(status2, 200);

    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
}
