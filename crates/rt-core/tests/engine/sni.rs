use rt_core::Runtime;

use super::support::{free_port, identity_for, js_string, repo_root};

/// Track K SNI end to end through the JS surface: a jsrex HTTPS server with two
/// SNI identities and a default presents a **distinct** certificate per hostname,
/// and the client dials `127.0.0.1` while presenting each hostname in SNI (via
/// `fetch(..., { address, caCert })`).
#[test]
fn serve_sni_presents_distinct_certificates() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-sni");
    std::fs::create_dir_all(&dir).unwrap();
    let port = free_port();
    let (ca, ka) = identity_for("a.example");
    let (cb, kb) = identity_for("b.example");
    let (cc, kc) = identity_for("c.example");

    let server_entry = dir.join("sni_server.mjs");
    let server_src = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{
    host: "127.0.0.1",
    port: {port},
    tls: {{
      identities: [
        {{ names: ["a.example"], cert: {ca}, key: {ka} }},
        {{ names: ["b.example"], cert: {cb}, key: {kb} }},
      ],
      default: {{ cert: {cc}, key: {kc} }},
    }},
  }},
  (req) => new Response("ok:" + req.url),
);
"#,
        port = port,
        ca = js_string(&ca),
        ka = js_string(&ka),
        cb = js_string(&cb),
        kb = js_string(&kb),
        cc = js_string(&cc),
        kc = js_string(&kc),
    );
    std::fs::write(&server_entry, server_src).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let client_entry = dir.join("sni_client.mjs");
    let client_src = format!(
        r#"
import {{ fetch }} from "rt:http";

const port = {port};
const caA = {ca};
const caB = {cb};
const caC = {cc};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const get = (name, ca) => fetch(`https://${{name}}/hi`, {{ address: `127.0.0.1:${{port}}`, caCert: ca }});

let up = false;
for (let i = 0; i < 60 && !up; i++) {{
  try {{ const r = await get("a.example", caA); up = r.status === 200; }}
  catch {{ await sleep(100); }}
}}
if (!up) throw new Error("server never came up");

const ra = await get("a.example", caA);
if (ra.status !== 200) throw new Error("a.example status " + ra.status);
const rb = await get("b.example", caB);
if (rb.status !== 200) throw new Error("b.example status " + rb.status);
// c.example is not an SNI identity: it falls back to the default cert.
const rc = await get("c.example", caC);
if (rc.status !== 200) throw new Error("c.example (default) status " + rc.status);

// b's CA must not verify a's certificate: the server really presents a different
// cert for a.example.
let rejected = false;
try {{ await get("a.example", caB); }} catch {{ rejected = true; }}
if (!rejected) throw new Error("a.example accepted a certificate it should not");

console.log("engine-sni: ok");
"#,
        port = port,
        ca = js_string(&ca),
        cb = js_string(&cb),
        cc = js_string(&cc),
    );
    std::fs::write(&client_entry, client_src).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("sni client module should run cleanly");

    let _ = server_thread;
}
