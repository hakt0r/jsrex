use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rt_core::Runtime;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::rustls::{
    self as rs,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use super::support::{
    free_port, https_identity, js_string, repo_root, run_bounded, unique_dir, BOUND,
};

/// Track K end to end: a jsrex HTTPS server (`serve({ tls })`, in its own
/// runtime/thread/reactor) is reached by `fetch("https://127.0.0.1:…")` on the
/// reactor, with the self-signed cert trusted via `caCert` — a real TLS
/// round-trip through the ring (ADR-0001/0002).
#[test]
fn fetch_https_reaches_a_jsrex_https_server() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-https");
    std::fs::create_dir_all(&dir).unwrap();
    let (cert_pem, key_pem) = https_identity();
    let port = free_port();
    let server_thread = spawn_https_server("https", port, &cert_pem, &key_pem);

    // The client: the main runtime, fetching its own loopback HTTPS server.
    let client_entry = dir.join("https_client.mjs");
    let client_src = format!(
        r#"
import {{ fetch, Response }} from "rt:std";

const ca = {cert};
let ok = false;
let lastErr = null;
for (let i = 0; i < 60 && !ok; i++) {{
  try {{
    const res = await fetch("https://127.0.0.1:{port}/hi", {{ caCert: ca }});
    const text = await res.text();
    if (res.status !== 200) throw new Error("status = " + res.status);
    if (text !== "pong:/hi") throw new Error("body = " + JSON.stringify(text));
    ok = true;
  }} catch (e) {{
    lastErr = e;
    await new Promise((r) => setTimeout(r, 100));
  }}
}}
if (!ok) throw lastErr ?? new Error("https fetch failed");
console.log("engine-https: ok");
"#,
        port = port,
        cert = js_string(&cert_pem),
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("https client module should run cleanly");

    // The server thread is a daemon; process exit reaps it.
    let _ = server_thread;
}

/// A request body larger than the initial 65,535-byte h2 window must still
/// complete: the server acknowledges buffered DATA as it arrives.
#[test]
fn h2_post_body_crosses_the_flow_control_window() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-h2-large");
    std::fs::create_dir_all(&dir).unwrap();
    let (cert_pem, key_pem) = https_identity();
    let port = free_port();
    let server = dir.join("h2_large_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  async (req) => new Response("len:" + (await req.bytes()).length),
);
"#,
        port = port,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    std::fs::write(&server, server_src).unwrap();
    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        if let Err(error) = rt.run_auto(server.to_str().unwrap()) {
            eprintln!("h2 large server: {error}");
        }
    });

    let client_entry = dir.join("h2_large_client.mjs");
    let client_src = format!(
        r#"
import {{ fetch }} from "rt:std";

const ca = {cert};
let ready = false;
for (let i = 0; i < 60 && !ready; i++) {{
  try {{
    const res = await fetch("https://127.0.0.1:{port}/hi", {{ caCert: ca }});
    ready = res.status === 200;
  }} catch {{
    await new Promise((r) => setTimeout(r, 100));
  }}
}}
if (!ready) throw new Error("server not ready");
const body = new Uint8Array(200 * 1024).fill(120);
const res = await fetch("https://127.0.0.1:{port}/echo", {{ method: "POST", body, caCert: ca }});
const text = await res.text();
if (res.status !== 200) throw new Error("status = " + res.status);
if (text !== "len:" + body.length) throw new Error("body = " + text);
console.log("engine-h2-large-body: ok");
"#,
        port = port,
        cert = js_string(&cert_pem),
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("large h2 body should complete");

    let _ = server_thread;
}

/// The global `fetch` (published at boot from `rt:http`) must take the TLS
/// transport for `https://` exactly as `rt:std`'s `fetch` does.
#[test]
fn global_fetch_is_tls_aware_and_matches_rt_std() {
    let (cert_pem, key_pem) = https_identity();
    let port = free_port();
    let server_thread = spawn_https_server("global-fetch", port, &cert_pem, &key_pem);

    let client = format!(
        r#"
import {{ fetch as stdFetch }} from "rt:std";

const ca = {cert};
const url = "https://127.0.0.1:{port}/hi";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until_up = async (call) => {{
  let last = null;
  for (let i = 0; i < 60; i++) {{
    try {{ return await call(); }} catch (e) {{ last = e; await sleep(100); }}
  }}
  throw last;
}};

const globalRes = await until_up(() => fetch(url, {{ caCert: ca }}));
eq(globalRes.status, 200, 'global status');
eq(await globalRes.text(), 'pong:/hi', 'global body');
const stdRes = await until_up(() => stdFetch(url, {{ caCert: ca }}));
eq(stdRes.status, 200, 'rt:std status');
eq(await stdRes.text(), 'pong:/hi', 'rt:std body');
"#,
        cert = js_string(&cert_pem),
        port = port,
    );
    run_bounded("global-fetch-tls", &client);

    let _ = server_thread;
}

/// A jsrex HTTPS server in its own runtime/thread, driven by the automatic loop.
fn spawn_https_server(
    tag: &str,
    port: u16,
    cert_pem: &str,
    key_pem: &str,
) -> std::thread::JoinHandle<()> {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("https_server.mjs");
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => new Response("pong:" + req.url),
);
"#,
        port = port,
        cert = js_string(cert_pem),
        key = js_string(key_pem),
    );
    std::fs::write(&entry, source).unwrap();
    std::thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        // Blocks: the bound listener keeps the automatic loop alive.
        let _ = rt.run_auto(entry.to_str().unwrap());
    })
}

/// A raw TLS server offering only `http/1.1` that streams a body in two writes,
/// so the client's first `pull` sees a chunk before the second is sent.
fn spawn_h1_stream_server(
    port: u16,
    cert_der: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(async move {
            let mut config = rs::ServerConfig::builder_with_provider(Arc::new(
                rs::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key)
            .expect("single cert");
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            let acceptor = TlsAcceptor::from(Arc::new(config));
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
                .await
                .expect("bind h1 stream server");
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut tls = acceptor.accept(tcp).await.expect("tls accept");
            let mut buf = [0u8; 2048];
            let _ = tls.read(&mut buf).await;
            tls.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello ",
            )
            .await
            .expect("head + first chunk");
            tls.flush().await.expect("flush");
            tokio::time::sleep(Duration::from_millis(400)).await;
            let _ = tls.write_all(b"world").await;
            let _ = tls.flush().await;
        });
    });
}

/// The client module both tests run: read the streamed body and require every
/// non-empty chunk to be a **view over the buffer it was decoded into**
/// (CONTRACTS §7), not a fresh `Uint8Array` copy.
fn stream_view_client(port: u16, cert_pem: &str) -> String {
    format!(
        r#"
import {{ fetch }} from "rt:std";

const ca = {cert};
let finished = false;
let lastErr = null;
for (let i = 0; i < 60 && !finished; i++) {{
  try {{
    const res = await fetch("https://127.0.0.1:{port}/stream", {{ caCert: ca }});
    if (res.status !== 200) throw new Error("status = " + res.status);
    const reader = res.body.getReader();
    let text = "";
    let sawView = false;
    for (;;) {{
      const {{ value, done }} = await reader.read();
      if (done) break;
      if (value.length > 0) {{
        if (typeof value.arena !== "number") throw new Error("chunk is not an arena view");
        if (value.buffer !== globalThis.core.arena(value.arena)) throw new Error("chunk does not alias its arena");
        sawView = true;
      }}
      text += new TextDecoder().decode(value);
      if (value.release) value.release();
    }}
    if (!sawView) throw new Error("no streamed chunk observed");
    if (text !== "hello world") throw new Error("body = " + JSON.stringify(text));
    finished = true;
  }} catch (e) {{
    lastErr = e;
    await new Promise((r) => setTimeout(r, 100));
  }}
}}
if (!finished) throw lastErr ?? new Error("https stream view failed");
console.log("engine-https-stream-view: ok");
"#,
        port = port,
        cert = js_string(cert_pem),
    )
}

/// TLS/HTTP/1.1 (`start_h1` / `TlsBody`): a streamed response chunk reaches JS as
/// an arena view over the buffer rustls decrypted into — not a copy.
#[test]
fn https_h1_stream_chunk_is_an_arena_view() {
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let cert_der = certified.cert.der().clone();
    let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(
        certified.signing_key.serialize_der(),
    ));
    let port = free_port();

    spawn_h1_stream_server(port, cert_der, key);
    run_bounded("https-stream-h1", &stream_view_client(port, &cert_pem));
}

/// HTTP/2 (`start_h2_body` / `H2Body`): the same guarantee over an ALPN `h2`
/// connection, against a real jsrex `serve({ tls })` runtime.
#[test]
fn https_h2_stream_chunk_is_an_arena_view() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-https-h2view");
    std::fs::create_dir_all(&dir).unwrap();
    let (cert_pem, key_pem) = https_identity();
    let port = free_port();

    let server_entry = dir.join("h2view_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response("hello world"),
);
"#,
        port = port,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    run_bounded("https-stream-h2", &stream_view_client(port, &cert_pem));

    let _ = server_thread;
}

fn spawn_module(entry: PathBuf) {
    std::thread::spawn(move || {
        let root = repo_root();
        let mut rt = Runtime::new(&root);
        let _ = rt.run_auto(entry.to_str().expect("utf-8 entry"));
    });
}

async fn read_until<S: AsyncRead + Unpin>(stream: &mut S, needle: &str) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    for _ in 0..100 {
        match tokio::time::timeout(Duration::from_millis(200), stream.read(&mut chunk)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&buf).contains(needle) {
                    break;
                }
            }
            _ => {}
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// Like [`read_until`], but a missing needle is a named phase failure within
/// [`BOUND`] instead of a silently short read.
async fn read_until_within<S: AsyncRead + Unpin>(
    stream: &mut S,
    needle: &str,
    phase: &str,
) -> String {
    let start = std::time::Instant::now();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while start.elapsed() < BOUND {
        match tokio::time::timeout(Duration::from_millis(200), stream.read(&mut chunk)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&buf).contains(needle) {
                    return String::from_utf8_lossy(&buf).into_owned();
                }
            }
            _ => {}
        }
    }
    panic!(
        "{phase}: never saw {needle:?} within {BOUND:?}; got {:?}",
        String::from_utf8_lossy(&buf)
    );
}

/// TLS/HTTP/1.1: a `ReadableStream` response from an `rt:http` handler is sent
/// as a chunked body after a real response head, not as a headless second write.
#[test]
fn https_h1_streaming_response_has_a_chunked_head() {
    let dir = std::env::temp_dir().join("jsrex-engine-https-stream-head");
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();

    let entry = dir.join("stream_server.mjs");
    std::fs::write(
        &entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";

const encode = (text) => new TextEncoder().encode(text)
serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response(
    new ReadableStream({{
      start(controller) {{
        controller.enqueue(encode("data: first\n\n"))
        controller.enqueue(encode("data: second\n\n"))
        controller.close()
      }},
    }}),
    {{ status: 201, headers: {{ "content-type": "text/event-stream", "x-test": "yes" }} }},
  ),
);
"#,
            port = port,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
        ),
    )
    .unwrap();
    spawn_module(entry);

    let mut roots = rs::RootCertStore::empty();
    roots.add(cert_der).expect("trust test cert");
    let mut config =
        rs::ClientConfig::builder_with_provider(Arc::new(rs::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let connector = TlsConnector::from(Arc::new(config));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let response = runtime.block_on(async move {
        let tcp = loop {
            match TcpStream::connect(("127.0.0.1", port)).await {
                Ok(tcp) => break tcp,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let name = ServerName::try_from("localhost").expect("server name");
        let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
        tls.write_all(
            b"POST /stream HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nhello",
        )
        .await
        .expect("stream request");
        read_until(&mut tls, "data: second").await
    });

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

/// More concurrent TLS connections than the per-connection slot arenas used to
/// hold: every one must complete a handshake and stay served.
#[test]
fn https_serves_more_than_256_concurrent_connections() {
    const CONNS: usize = 300;

    let dir = std::env::temp_dir().join(format!("jsrex-engine-https-many-{}", free_port()));
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();

    let entry = dir.join("many_server.mjs");
    std::fs::write(
        &entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response("pong"),
);
"#,
            port = port,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
        ),
    )
    .unwrap();
    spawn_module(entry);

    let mut roots = rs::RootCertStore::empty();
    roots.add(cert_der).expect("trust test cert");
    let mut config =
        rs::ClientConfig::builder_with_provider(Arc::new(rs::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let connector = TlsConnector::from(Arc::new(config));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let responses = runtime.block_on(async move {
        let mut tls = Vec::with_capacity(CONNS);
        for _ in 0..CONNS {
            let tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            let name = ServerName::try_from("localhost").expect("server name");
            tls.push(connector.connect(name, tcp).await.expect("tls handshake"));
        }
        let mut served = 0;
        for stream in &mut tls {
            stream
                .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .await
                .expect("request");
            if read_until(stream, "pong").await.contains("HTTP/1.1 200") {
                served += 1;
            }
        }
        served
    });

    assert_eq!(
        responses, CONNS,
        "every live TLS connection must be answered"
    );
}

/// A broken peer must never mute the listener. Peers that speak garbage from
/// the first byte, and peers that complete a handshake and then send a corrupt
/// record, stay connected while healthy clients are still answered — on every
/// new connection, not just the first one after the failure.
#[test]
fn poisoned_tls_peers_do_not_mute_the_https_listener() {
    let dir = std::env::temp_dir().join(format!("jsrex-engine-https-poison-{}", free_port()));
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();

    let entry = dir.join("poison_server.mjs");
    std::fs::write(
        &entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response("pong"),
);
"#,
            port = port,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
        ),
    )
    .unwrap();
    spawn_module(entry);

    let mut roots = rs::RootCertStore::empty();
    roots.add(cert_der).expect("trust test cert");
    let mut config =
        rs::ClientConfig::builder_with_provider(Arc::new(rs::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let connector = TlsConnector::from(Arc::new(config));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    runtime.block_on(async move {
        // Garbage record headers: valid length, impossible TLS version.
        let mut poisoned = Vec::new();
        for _ in 0..6 {
            let mut tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            tcp.write_all(&[
                0x16, 0x03, 0x09, 0x00, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ])
            .await
            .expect("garbage");
            poisoned.push(tcp);
        }

        // A real handshake, then ciphertext rustls cannot decrypt.
        for _ in 0..3 {
            let tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            let name = ServerName::try_from("localhost").expect("server name");
            let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
            tls.get_mut()
                .0
                .write_all(&[
                    0x17, 0x03, 0x03, 0x00, 0x08, b'j', b'u', b'n', b'k', b'!', b'!', b'!', b'!',
                ])
                .await
                .expect("corrupt record");
            poisoned.push(tls.into_inner().0);
        }

        tokio::time::sleep(Duration::from_millis(100)).await;

        for round in 0..3 {
            let tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            let name = ServerName::try_from("localhost").expect("server name");
            let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
            tls.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .await
                .expect("request");
            let response = read_until(&mut tls, "pong").await;
            assert!(
                response.contains("HTTP/1.1 200"),
                "healthy client muted after poison (round {round}):\n{response}"
            );
        }

        drop(poisoned);
    });
}

/// A TLS connection moves from runtime A to runtime B on the state plane: A
/// answers the first keep-alive request and passes the live connection; B's
/// `serve({ adoptTls })` answers the next one on the same socket. The rustls
/// state machine (and therefore the session) moved as-is.
#[test]
fn tls_connection_moves_between_runtimes_on_the_state_plane() {
    let dir = unique_dir("https-handoff");
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();
    let channel = format!("jsrex-tls-handoff-{port}-{}", std::process::id());

    let a_entry = dir.join("handoff_a.mjs");
    std::fs::write(
        &a_entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";
const server = serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => {{
    if (req.url === "/first") {{
      setTimeout(async () => {{
        await server.passConnection(req.connId, {channel:?});
      }}, 150);
      return new Response("marker-from-a");
    }}
    return new Response("a-served:" + req.url);
  }},
);
"#,
            port = port,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
            channel = channel,
        ),
    )
    .unwrap();

    let b_entry = dir.join("handoff_b.mjs");
    let adopted = dir.join("adopted");
    std::fs::write(
        &b_entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";
import {{ effect }} from "rt:signals";
import {{ writeFile }} from "rt:io";
const server = serve(
  {{ adoptTls: {channel:?}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => new Response("worker-b:" + req.url),
);
let signaled = false;
const stop = effect(() => {{
  if (signaled || server.connectionCount.value === 0) return;
  signaled = true;
  stop();
  writeFile({adopted}, "adopted");
}});
"#,
            channel = channel,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
            adopted = js_string(&adopted.display().to_string()),
        ),
    )
    .unwrap();

    spawn_module(a_entry);
    spawn_module(b_entry);

    let mut roots = rs::RootCertStore::empty();
    roots.add(cert_der).expect("trust test cert");
    let mut config =
        rs::ClientConfig::builder_with_provider(Arc::new(rs::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let connector = TlsConnector::from(Arc::new(config));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let response = runtime.block_on(async move {
        let connect_start = std::time::Instant::now();
        let tcp = loop {
            match TcpStream::connect(("127.0.0.1", port)).await {
                Ok(tcp) => break tcp,
                Err(_) if connect_start.elapsed() < BOUND => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                Err(error) => panic!("server never listened: {error}"),
            }
        };
        let name = ServerName::try_from("localhost").expect("server name");
        let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
        tls.write_all(b"GET /first HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .expect("first request");
        let first = read_until_within(&mut tls, "marker-from-a", "A's first response").await;
        // The pass is a readiness event, not a duration: B writes the marker
        // only once the adopted connection is live (its connection-count cell).
        let wait_start = std::time::Instant::now();
        while !std::fs::read_to_string(&adopted).is_ok_and(|text| !text.is_empty()) {
            if wait_start.elapsed() > BOUND {
                panic!(
                    "B never adopted the connection (marker {})",
                    adopted.display()
                );
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tls.write_all(b"GET /second HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .expect("second request");
        let second = read_until_within(&mut tls, "worker-b:/second", "B's adopted response").await;
        format!("{first}\n{second}")
    });

    assert!(
        response.contains("marker-from-a"),
        "A answered the first request: {response}"
    );
    assert!(
        response.contains("worker-b:/second"),
        "B served the passed connection: {response}"
    );
    assert!(
        !response.contains("a-served:/second"),
        "A must not answer after passing: {response}"
    );
}

/// A peer that closes before the handshake finishes must reject the fetch.
/// It used to count as success, so `TlsClient::handshake` re-entered `pump`
/// forever with `eof` set and no await in between — the engine loop stopped
/// ticking and every host behind the gateway muted.
#[test]
fn fetch_rejects_a_peer_that_closes_during_the_handshake() {
    let port = free_port();
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).expect("bind closer");
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            drop(stream);
        }
    });

    run_bounded(
        "https-closes-mid-handshake",
        &format!(
            r#"
import {{ fetch }} from "rt:std";

let rejected = false;
try {{
  await fetch("https://127.0.0.1:{port}/");
}} catch (e) {{
  rejected = true;
}}
if (!rejected) throw new Error("fetch resolved against a peer that closed during the handshake");
console.log("engine-https: closed mid-handshake rejected");
"#,
        ),
    );
}
