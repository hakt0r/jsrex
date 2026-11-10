use super::support::{https_identity, identity_for, js_string, run_bounded};

/// Track K end to end through the JS surface: a `rt:quic` HTTP/3 server and a
/// `quicFetch` client in the **same** runtime, driven by one reactor drain per
/// tick. A real QUIC handshake and HTTP/3 request/response over loopback
/// (ADR-0004) — nothing mocked.
///
/// It also pins the zero-copy handoff (CONTRACTS §7): both the request body the
/// handler reads and the response body the client receives arrive as a
/// `Uint8Array` **view over the native buffer quinn-proto produced**, not a copy.
#[test]
fn quic_serve_and_fetch_round_trip() {
    let (cert_pem, key_pem) = https_identity();
    let body = format!(
        r#"
import {{ serve, quicFetch }} from "rt:quic";

const is_view = (u8) => typeof u8.arena === "number" && u8.buffer === globalThis.core.arena(u8.arena);

const server = serve(
  {{ host: "127.0.0.1", port: 0, cert: {cert}, key: {key} }},
  (req) => {{
    const seen = new TextDecoder().decode(req.body);
    return {{
      status: 200,
      headers: {{ "content-type": "text/plain" }},
      body: "echo:" + seen + ":reqview=" + is_view(req.body) + req.url,
    }};
  }},
);

let done = null;
quicFetch("https://127.0.0.1:" + server.port + "/hi", {{ method: "POST", body: "ping", caPem: {cert} }}).then(
  (r) => {{ done = r }},
  (e) => {{ done = e }},
);

const start = Date.now();
while (done === null && Date.now() - start < 8000) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
if (done === null) throw new Error("quic fetch timed out");
if (done instanceof Error) throw done;
if (done.status !== 200) throw new Error("status = " + done.status);
if (typeof done.body.arena !== "number") throw new Error("response body is not an arena view");
if (done.body.buffer !== globalThis.core.arena(done.body.arena)) throw new Error("response body does not alias its arena");
const text = new TextDecoder().decode(done.body);
if (text !== "echo:ping:reqview=true/hi") throw new Error("body = " + JSON.stringify(text));
done.body.release();
console.log("engine-quic: ok");
"#,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    run_bounded("quic", &body);
}

/// A handler may `await`: the tick starts it and the promise's resolution submits
/// the response on a later tick. The connection keeps serving while it is pending,
/// and the request body view stays valid until the handler settles.
#[test]
fn quic_async_handler_awaits_before_responding() {
    let (cert_pem, key_pem) = https_identity();
    let body = format!(
        r#"
import {{ serve, quicFetch }} from "rt:quic";

// rt:quic arms a 30s request-deadline timer for any async handler; the runtime
// waits for that op even after the response settles, so cap it for this test.
const native_timeout = globalThis.setTimeout;
globalThis.setTimeout = (fn, ms = 0, ...args) => native_timeout(fn, ms > 5000 ? 1000 : ms, ...args);

const server = serve(
  {{ host: "127.0.0.1", port: 0, cert: {cert}, key: {key}, idleTimeoutMs: 1000 }},
  async (req) => {{
    await new Promise((resolve) => setTimeout(resolve, 25));
    const seen = new TextDecoder().decode(req.body);
    return {{ status: 200, headers: {{ "content-type": "text/plain" }}, body: "async:" + seen }};
  }},
);

let done = null;
quicFetch("https://127.0.0.1:" + server.port + "/wait", {{ method: "POST", body: "ping", caPem: {cert}, timeoutMs: 1000 }}).then(
  (r) => {{ done = r }},
  (e) => {{ done = e }},
);

const start = Date.now();
while (done === null && Date.now() - start < 8000) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
if (done === null) throw new Error("async quic handler never responded");
if (done instanceof Error) throw done;
if (done.status !== 200) throw new Error("status = " + done.status);
const text = new TextDecoder().decode(done.body);
if (text !== "async:ping") throw new Error("body = " + JSON.stringify(text));
done.body.release();
server.close();
console.log("engine-quic: async ok");
"#,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    run_bounded("quic-async", &body);
}

/// A request and a response each larger than one QUIC flow-control window are
/// reassembled correctly, and both cross the JS boundary as arena-backed views
/// (CONTRACTS §7) rather than copies.
#[test]
fn quic_large_bodies_arrive_as_arena_views() {
    let (cert_pem, key_pem) = https_identity();
    let body = format!(
        r#"
import {{ serve, quicFetch }} from "rt:quic";

const REQ_LEN = 2 * 1024 * 1024;
const RESP_LEN = 3 * 1024 * 1024;
const pattern = (len, seed) => {{
  const bytes = new Uint8Array(len);
  for (let i = 0; i < len; i++) bytes[i] = (seed + i % 251) & 255;
  return bytes;
}};
const matches = (a, b) => {{
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}};
const is_view = (u8) => typeof u8.arena === "number" && u8.buffer === globalThis.core.arena(u8.arena);
const request_body = pattern(REQ_LEN, 7);
const response_body = pattern(RESP_LEN, 23);

const server = serve(
  {{ host: "127.0.0.1", port: 0, cert: {cert}, key: {key}, maxConcurrentStreams: 4, idleTimeoutMs: 2000 }},
  (req) => {{
    if (!is_view(req.body)) throw new Error("request body is not an arena view");
    if (!matches(req.body, request_body)) throw new Error("request body was corrupted");
    return {{ status: 200, headers: {{ "x-request-bytes": String(req.body.length) }}, body: response_body }};
  }},
);

let done = null;
quicFetch("https://127.0.0.1:" + server.port + "/big", {{ method: "POST", body: request_body, caPem: {cert} }}).then(
  (r) => {{ done = r }},
  (e) => {{ done = e }},
);

const start = Date.now();
while (done === null && Date.now() - start < 30000) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
if (done === null) throw new Error("large quic transfer timed out");
if (done instanceof Error) throw done;
if (done.status !== 200) throw new Error("status = " + done.status);
if (done.headers.get("x-request-bytes") !== String(REQ_LEN)) throw new Error("server saw " + done.headers.get("x-request-bytes"));
if (!is_view(done.body)) throw new Error("response body is not an arena view");
if (!matches(done.body, response_body)) throw new Error("response body was corrupted");
done.body.release();
console.log("engine-quic: large ok");
"#,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    run_bounded("quic-large", &body);
}

/// A response body that is already an arena view (`readFile`'s result) crosses
/// `op_quic_respond` as a `bodyRef`, so the h3 send reads arena memory instead of
/// staging a `Vec`. The body is 2 MiB — larger than the 1 MiB read granule and
/// far larger than any tx staging slot — and round-trips byte-exactly.
#[test]
fn quic_response_body_is_zero_copy() {
    let contents: Vec<u8> = (0..2_000_000u32).map(|i| (i % 251) as u8).collect();
    let dir = std::env::temp_dir().join("jsrex-engine-quic-body");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("payload.bin");
    std::fs::write(&path, &contents).unwrap();
    let (cert_pem, key_pem) = https_identity();
    let body = format!(
        r#"
import {{ serve, quicFetch }} from "rt:quic";
import {{ readFile }} from "rt:std";

const source = await readFile({path});
if (typeof source.arena !== "number") throw new Error("readFile did not return an arena view");
const server = serve(
  {{ host: "127.0.0.1", port: 0, cert: {cert}, key: {key}, idleTimeoutMs: 2000 }},
  () => ({{ status: 200, headers: {{ "content-type": "application/octet-stream" }}, body: source }}),
);

let done = null;
quicFetch("https://127.0.0.1:" + server.port + "/file", {{ caPem: {cert} }}).then(
  (r) => {{ done = r }},
  (e) => {{ done = e }},
);

const start = Date.now();
while (done === null && Date.now() - start < 30000) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
if (done === null) throw new Error("quic file response timed out");
if (done instanceof Error) throw done;
if (done.status !== 200) throw new Error("status = " + done.status);
if (typeof done.body.arena !== "number") throw new Error("response body is not an arena view");
if (done.body.length !== source.length) throw new Error("length = " + done.body.length + " want " + source.length);
for (let i = 0; i < source.length; i++) {{
  if (done.body[i] !== (i % 251)) throw new Error("byte " + i + " = " + done.body[i]);
}}
done.body.release();
console.log("engine-quic: zero-copy response ok");
"#,
        path = js_string(path.to_str().unwrap()),
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    run_bounded("quic-zero-copy", &body);
}

/// An unanswered in-flight client request must not leak a handle forever: the
/// tick reaps it once its bounded deadline elapses, rejecting the fetch. The
/// silent UDP socket accepts the datagrams and never replies, so without the
/// reaping path this fetch would hang until QUIC's own much longer idle timeout.
#[test]
fn quic_fetch_is_reaped_when_unanswered() {
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").expect("silent socket");
    let port = silent.local_addr().expect("silent addr").port();
    let body = format!(
        r#"
import {{ quicFetch }} from "rt:quic";

let done = null;
const started = Date.now();
quicFetch("https://127.0.0.1:{port}/x", {{ insecure: true, timeoutMs: 300 }}).then(
  (r) => {{ done = r }},
  (e) => {{ done = e }},
);

const start = Date.now();
while (done === null && Date.now() - start < 4000) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
if (done === null) throw new Error("unanswered quic fetch was never reaped");
if (!(done instanceof Error)) throw new Error("expected a timeout error, got " + JSON.stringify(done));
const elapsed = Date.now() - started;
if (elapsed > 3000) throw new Error("reaped too late: " + elapsed + "ms");
console.log("engine-quic: reaped");
"#,
        port = port,
    );
    run_bounded("quic-reap", &body);
}

/// HTTP/3 must select the certificate by SNI and expose the target authority.
/// The identity list is ordered so the *default* (first) identity is the wrong
/// one for the requested name: a successful fetch proves the resolver picked by
/// SNI, and the handler sees `host` even though HTTP/3 has no such header.
#[test]
fn quic_sni_selects_the_identity_and_exposes_the_authority() {
    let (named_cert, named_key) = identity_for("localhost");
    let (other_cert, other_key) = identity_for("other.localhost");
    let body = format!(
        r#"
import {{ serve, quicFetch }} from "rt:quic";

const server = serve(
  {{
    host: "127.0.0.1",
    port: 0,
    cert: {named_cert},
    key: {named_key},
    identities: [
      {{ names: ["other.localhost"], cert: {other_cert}, key: {other_key} }},
      {{ names: ["localhost"], cert: {named_cert}, key: {named_key} }},
    ],
  }},
  (req) => ({{
    status: 200,
    headers: {{ "content-type": "text/plain" }},
    body: "host=" + (req.headers.get("host") ?? "") + " url=" + req.url,
  }}),
);

let done = null;
quicFetch("https://localhost:" + server.port + "/sni", {{ address: "127.0.0.1", caPem: {named_cert} }}).then(
  (r) => {{ done = r }},
  (e) => {{ done = e }},
);

const start = Date.now();
while (done === null && Date.now() - start < 8000) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
if (done === null) throw new Error("quic fetch timed out");
if (done instanceof Error) throw done;
if (done.status !== 200) throw new Error("status = " + done.status);
const text = new TextDecoder().decode(done.body);
const want = "host=localhost:" + server.port + " url=/sni";
if (text !== want) throw new Error("body = " + JSON.stringify(text) + " want " + JSON.stringify(want));
done.body.release();
console.log("engine-quic: sni ok");
"#,
        named_cert = js_string(&named_cert),
        named_key = js_string(&named_key),
        other_cert = js_string(&other_cert),
        other_key = js_string(&other_key),
    );
    run_bounded("quic-sni", &body);
}

#[test]
fn quic_sni_picks_a_wildcard_identity() {
    let (wild_cert, wild_key) = identity_for("*.example.com");
    let (default_cert, default_key) = identity_for("localhost");
    let body = format!(
        r#"
import {{ serve, quicFetch }} from "rt:quic";

const server = serve(
  {{
    host: "127.0.0.1",
    port: 0,
    cert: {default_cert},
    key: {default_key},
    identities: [
      {{ names: ["localhost"], cert: {default_cert}, key: {default_key} }},
      {{ names: ["*.example.com"], cert: {wild_cert}, key: {wild_key} }},
    ],
  }},
  (req) => ({{ status: 200, body: "host=" + (req.headers.get("host") ?? "") }}),
);

let done = null;
quicFetch("https://www.example.com:" + server.port + "/w", {{ address: "127.0.0.1", caPem: {wild_cert} }}).then(
  (r) => {{ done = r }},
  (e) => {{ done = e }},
);

const start = Date.now();
while (done === null && Date.now() - start < 8000) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 2));
}}
if (done === null) throw new Error("quic fetch timed out");
if (done instanceof Error) throw done;
const text = new TextDecoder().decode(done.body);
if (text !== "host=www.example.com:" + server.port) throw new Error("body = " + JSON.stringify(text));
done.body.release();
console.log("engine-quic: wildcard ok");
"#,
        default_cert = js_string(&default_cert),
        default_key = js_string(&default_key),
        wild_cert = js_string(&wild_cert),
        wild_key = js_string(&wild_key),
    );
    run_bounded("quic-wild", &body);
}
