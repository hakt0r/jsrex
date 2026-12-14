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

mod read_until_within_1;
pub(crate) use read_until_within_1::*;
mod tls_connection_moves_bet_2;
