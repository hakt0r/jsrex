use super::*;

#[test]
pub(crate) fn fetch_completes_a_zero_length_body() {
    let upstream = Upstream::answer(redirect_response());
    let port = upstream.port;
    let source = format!(
        r#"
import {{ fetch }} from "rt:std"

const res = await fetch("http://127.0.0.1:{port}/api/schema", {{ redirect: "manual" }})
const first = await res.body.getReader().read()
ok(first.done === true, "zero-length body was not done")
ok(res.status === 302, "status was " + res.status)
"#,
    );
    run_bounded("fetch-zero-length", &source);
    upstream.join();
}


#[test]
pub(crate) fn h2c_proxy_relays_a_bodyless_redirect() {
    let upstream = Upstream::answer(redirect_response());
    let upstream_port = upstream.port;
    let proxy_port = free_port();
    let dir = std::env::temp_dir().join("jsrex-engine-proxy-h2c");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("proxy.mjs");
    let source = proxy_source(proxy_port, upstream_port, "rt:http", ", h2c: true");
    std::fs::write(&entry, source).unwrap();

    let server_root = repo_root();
    let server = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(entry.to_str().unwrap());
    });

    let client_source = format!(
        r#"
import {{ fetch }} from "rt:std"

let last = null
for (let i = 0; i < 60; i++) {{
  try {{
    const res = await fetch("http://127.0.0.1:{proxy_port}/api/schema", {{ h2c: true, redirect: "manual" }})
    const body = await res.text()
    eq(res.status, 302, "status")
    eq(body, "", "body")
    await fetch("http://127.0.0.1:{proxy_port}/__jsrex_drained", {{ h2c: true }}).catch(() => {{}})
    console.log("engine-proxy-h2c: ok")
    last = null
    break
  }} catch (error) {{
    last = error
    await new Promise((r) => setTimeout(r, 100))
  }}
}}
if (last) throw last
"#,
    );
    run_bounded("proxy-h2c", &client_source);
    upstream.join();
    drop(server);
}
