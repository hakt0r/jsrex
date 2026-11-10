use rt_core::Runtime;

use super::support::{free_port, identity_for, js_string, repo_root};

/// Track K hot reload over the JS surface: `server.reload()` swaps a file-backed
/// identity with no rebind, and `reload: true` auto-watches the cert file (an
/// edit is picked up with no request).
#[test]
fn serve_reload_swaps_certificate_over_js() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-reload");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let (ca, ka) = identity_for("reload.example");
    let (cb, kb) = identity_for("reload.example");

    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    std::fs::write(&cert_path, &ca).unwrap();
    std::fs::write(&key_path, &ka).unwrap();

    let server_entry = dir.join("reload_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

let server;
server = serve(
  {{
    host: "127.0.0.1",
    port: {port},
    reload: true,
    tls: {{ identities: [{{ names: ["reload.example"], certPath: {cert}, keyPath: {key} }}] }},
  }},
  (req) => {{
    if (req.url === "/reload") {{ server.reload(); return new Response("reloaded"); }}
    return new Response("ok");
  }},
);
"#,
        port = port,
        cert = js_string(cert_path.to_str().unwrap()),
        key = js_string(key_path.to_str().unwrap()),
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let client_entry = dir.join("reload_client.mjs");
    let client_src = format!(
        r#"
import {{ fetch, writeFile }} from "rt:std";

const port = {port};
const certPath = {cert};
const keyPath = {keyPath};
const caA = {ca};
const caB = {cb};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const get = (path, ca) =>
  fetch(`https://reload.example${{path}}`, {{ address: `127.0.0.1:${{port}}`, caCert: ca }});

// Poll until the request either succeeds (want=true) or fails (want=false).
async function check(want, ca, path) {{
  let last = "(no attempt)";
  for (let i = 0; i < 120; i++) {{
    try {{
      const r = await get(path, ca);
      last = "status " + r.status;
      if (want && r.status === 200) return;
    }} catch (e) {{
      last = String(e);
      if (!want) return;
    }}
    await sleep(50);
  }}
  throw new Error(`expected ${{want ? "success" : "failure"}} for ${{path}}: ${{last}}`);
}}

// Phase 1: cert A is served.
await check(true, caA, "/");
await check(false, caB, "/");

// Phase 2: manual reload to cert B (no rebind).
await writeFile(certPath, {cb});
await writeFile(keyPath, {kb});
// The auto-watch may already have applied B before /reload arrives; probe with
// B, which is what the listener must serve once the files are swapped.
await check(true, caB, "/reload");
await check(true, caB, "/");
await check(false, caA, "/");

// Phase 3: auto-watch — writing cert A back is picked up with no request.
await writeFile(certPath, {ca});
await writeFile(keyPath, {ka});
await check(true, caA, "/");
await check(false, caB, "/");

console.log("engine-reload: ok");
"#,
        port = port,
        cert = js_string(cert_path.to_str().unwrap()),
        keyPath = js_string(key_path.to_str().unwrap()),
        ca = js_string(&ca),
        cb = js_string(&cb),
        ka = js_string(&ka),
        kb = js_string(&kb),
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("reload client module should run cleanly");

    let _ = server_thread;
}
