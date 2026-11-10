//! `https://` response body reads must treat rustls's plaintext-buffer
//! backpressure as a stall, never as a fetch error. A dedicated test target so
//! the burst does not contend with the timing-sensitive handoff tests in
//! `engine_smoke`.

#![cfg(feature = "engine-core")]
#![allow(dead_code)]

use rt_core::Runtime;

#[path = "engine/support.rs"]
mod support;

use support::{free_port, https_identity, js_string, repo_root, run_bounded};

const CHUNKS: usize = 2;
const CHUNK_BYTES: usize = 32 * 1024;
const EXPECTED: usize = CHUNKS * CHUNK_BYTES;

/// A jsrex HTTPS server that streams `CHUNKS` × `CHUNK_BYTES` per response.
/// Rustls buffers at most 16 KiB of received plaintext; a larger burst before
/// the client drains it used to surface `received plaintext buffer full`.
fn spawn_https_burst_server(port: u16, cert_pem: &str, key_pem: &str) {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-https-burst");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("burst_server.mjs");
    let source = format!(
        r#"
import {{ serve, Response }} from "rt:http";

const CHUNKS = {chunks}
const CHUNK = new Uint8Array({chunk_bytes}).fill(97)

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () =>
    new Response(
      new ReadableStream({{
        start(controller) {{
          for (let i = 0; i < CHUNKS; i++) controller.enqueue(CHUNK)
          controller.close()
        }},
      }}),
    ),
);
"#,
        chunks = CHUNKS,
        chunk_bytes = CHUNK_BYTES,
        port = port,
        cert = js_string(cert_pem),
        key = js_string(key_pem),
    );
    std::fs::write(&entry, source).unwrap();
    std::thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        let _ = rt.run_auto(entry.to_str().unwrap());
    });
}

/// Drain a response larger than one rustls plaintext slot over and over.
#[test]
fn https_fetch_drains_a_burst_larger_than_one_plaintext_slot() {
    let (cert_pem, key_pem) = https_identity();
    let port = free_port();
    spawn_https_burst_server(port, &cert_pem, &key_pem);

    let client = format!(
        r#"
import {{ fetch }} from "rt:std";

const ca = {cert};
const url = "https://127.0.0.1:{port}/burst";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until_up = async (call) => {{
  let last = null;
  for (let i = 0; i < 60; i++) {{
    try {{ return await call(); }} catch (e) {{ last = e; await sleep(100); }}
  }}
  throw last;
}};

const first = await until_up(() => fetch(url, {{ caCert: ca }}));
eq(first.status, 200, 'first status');
eq((await first.text()).length, {expected}, 'first body');

for (let i = 0; i < 20; i++) {{
  const res = await fetch(url, {{ caCert: ca }});
  eq(res.status, 200, `iteration ${{i}} status`);
  eq((await res.text()).length, {expected}, `iteration ${{i}} body`);
}}
console.log('engine-https-burst: ok');
"#,
        cert = js_string(&cert_pem),
        port = port,
        expected = EXPECTED,
    );
    run_bounded("https-burst-client", &client);
}
