use rt_core::Runtime;

use super::support::{free_port, repo_root};

/// Track K cleartext: `serve({ h2c: true })` (a real jsrex runtime on its own
/// thread/reactor) answers a prior-knowledge h2c `fetch(..., { h2c: true })` with
/// HTTP/2, and a plaintext `fetch("http://…")` — the `rt:net` HTTP/1.1 client —
/// on the *same* listener.
#[test]
fn cleartext_h2c_and_http1_share_a_listener() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-h2c");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();

    let server_entry = dir.join("h2c_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve({{ host: "127.0.0.1", port: {port}, h2c: true }}, (req) => new Response("pong:" + req.url));
"#,
        port = port,
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let client_entry = dir.join("h2c_client.mjs");
    let client_src = format!(
        r#"
import {{ fetch }} from "rt:std";

let ok = false;
let lastErr = null;
for (let i = 0; i < 60 && !ok; i++) {{
  try {{
    const h2 = await fetch("http://127.0.0.1:{port}/h2", {{ h2c: true }});
    const h2t = await h2.text();
    if (h2.status !== 200) throw new Error("h2 status = " + h2.status);
    if (h2t !== "pong:/h2") throw new Error("h2 body = " + JSON.stringify(h2t));

    const h1 = await fetch("http://127.0.0.1:{port}/h1");
    const h1t = await h1.text();
    if (h1.status !== 200) throw new Error("h1 status = " + h1.status);
    if (h1t !== "pong:/h1") throw new Error("h1 body = " + JSON.stringify(h1t));
    ok = true;
  }} catch (e) {{
    lastErr = e;
    await new Promise((r) => setTimeout(r, 100));
  }}
}}
if (!ok) throw lastErr ?? new Error("cleartext h2c/http1 failed");
console.log("engine-h2c: ok");
"#,
        port = port,
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("h2c client module should run cleanly");

    let _ = server_thread;
}
