use rt_core::Runtime;

use super::support::{free_port, js_string, repo_root, run_bounded, run_with_modules};

#[test]
fn acme_account_keys_round_trip_through_jwk() {
    let body = r#"
const algorithm = { name: "ECDSA", namedCurve: "P-256" };
const pair = await crypto.subtle.generateKey(algorithm, true, ["sign", "verify"]);
const jwk = await crypto.subtle.exportKey("jwk", pair.privateKey);
ok(typeof jwk.d === "string", "private JWK lost d");
ok(jwk.kty === "EC" && jwk.crv === "P-256", "wrong JWK curve");
const key = await crypto.subtle.importKey("jwk", jwk, algorithm, true, ["sign"]);
const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, utf8("acme"));
ok(signature.byteLength === 64, "ES256 signature must be r||s");
console.log("engine-dev-jwk: ok");
"#;
    run_bounded("dev-jwk", body);
}

#[test]
fn shared_acme_module_resolves() {
    let body = r#"
import { challengeType } from "rt:acme";
ok(challengeType(["a.test"]) === "http-01", "plain names default to http-01");
ok(challengeType(["*.a.test"]) === "dns-01", "wildcards require dns-01");
console.log("engine-acme-resolve: ok");
"#;
    run_bounded("acme-resolve", body);
}

#[test]
fn gateway_module_loads() {
    let body = r#"
import { startGateway } from "rt:gateway";
ok(typeof startGateway === "function", "startGateway missing");
console.log("engine-gateway: ok");
"#;
    run_bounded("gateway-module", body);
}

#[test]
fn dns_module_loads() {
    let body = r#"
import { createControl, loadReplicas, createProvider, dnsMismatches, startReplication } from "rt:dns";
ok(typeof createControl === "function", "createControl missing");
ok(typeof loadReplicas === "function", "loadReplicas missing");
ok(typeof createProvider === "function", "createProvider missing");
ok(typeof dnsMismatches === "function", "dnsMismatches missing");
ok(typeof startReplication === "function", "startReplication missing");
console.log("engine-dns: ok");
"#;
    run_bounded("dns-module", body);
}

#[test]
fn gateway_dns_provider_splices_and_retries() {
    let provider = repo_root().join("js/rt/dns/provider.js");
    let source = format!("file://{}", provider.to_str().expect("provider path"));
    let body = format!(
        r#"
import {{ createProvider }} from {source};
let calls = 0;
const state = {{ seq: 1, text: ". example:\n. other:9.9.9.9:300\n" }};
const control = {{
  zone: async () => ({{ ok: true, seq: state.seq, text: state.text }}),
  publish: async (text) => {{
    calls += 1;
    if (calls === 1) {{
      state.seq = 2;
      state.text = ". example:\n. other:9.9.9.9:300\n. third:1.1.1.1:300\n";
      return {{ ok: false, code: "conflict" }};
    }}
    state.text = text;
    state.seq += 1;
    return {{ ok: true, seq: state.seq }};
  }},
}};
const dns = createProvider(control);
await dns.present({{ record: "_acme-challenge.example", value: "v1" }});
ok(state.text.includes("' _acme-challenge.example:v1:60"), "TXT missing after publish");
ok(state.text.includes(". third:1.1.1.1:300"), "retry lost the reloaded zone");
ok(calls === 2, "conflict should retry once");
await dns.cleanup({{ record: "_acme-challenge.example", value: "v1" }});
ok(!state.text.includes("_acme-challenge"), "TXT not removed");
console.log("gateway-dns-provider: ok");
"#,
        source = js_string(&source),
    );
    run_bounded("gateway-dns-provider", &body);
}

#[test]
fn local_certificates_are_issued_once_and_then_reused() {
    let dir = std::env::temp_dir().join("jsrex-engine-dev-certs");
    let _ = std::fs::remove_dir_all(&dir);
    let body = format!(
        r#"
import {{ localCertificate }} from "rt:dev";
const first = await localCertificate({{ dir: {dir}, names: ["dev.test"] }});
const second = await localCertificate({{ dir: {dir}, names: ["dev.test"] }});
ok(first.cert.includes("BEGIN CERTIFICATE"), "leaf missing");
ok(first.ca.includes("BEGIN CERTIFICATE"), "ca missing");
ok(first.reissued === true, "first issue should be fresh");
ok(second.reissued === false, "second issue should reuse");
console.log("engine-dev-certs: ok");
"#,
        dir = js_string(dir.to_str().unwrap()),
    );
    run_with_modules("dev-certs", &body, &[("rt-dev", "rt:dev")], &[]);
}

#[test]
fn https_static_body_survives_http2() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-dev-https");
    let site = dir.join("site");
    let tls_dir = dir.join("tls");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "<h1>tls-body</h1>").unwrap();
    let issued = rt_dev::local_certificate(
        &tls_dir,
        &["localhost".to_string(), "127.0.0.1".to_string()],
        false,
    )
    .expect("dev certificate");
    let port = free_port();

    let server_entry = dir.join("server.mjs");
    let server_source = format!(
        r#"
import {{ createDevServer }} from "rt:dev";
await createDevServer({{
  root: {root},
  host: "127.0.0.1",
  port: {port},
  tls: {{ cert: {cert}, key: {key} }},
}});
"#,
        root = js_string(site.to_str().unwrap()),
        port = port,
        cert = js_string(&issued.cert),
        key = js_string(&issued.key),
    );
    std::fs::write(&server_entry, server_source).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let client_entry = dir.join("client.mjs");
    let client_source = format!(
        r#"
import {{ fetch }} from "rt:std";
const ok = (value, message) => {{ if (!value) throw new Error(message) }};
let reached = false;
const deadline = Date.now() + 8000;
while (Date.now() < deadline && !reached) {{
  const response = await fetch("https://127.0.0.1:{port}/", {{ caCert: {ca} }}).catch(() => null);
  if (response?.status === 200) {{
    const body = await response.text();
    ok(body.includes("<h1>tls-body</h1>"), "HTTPS/2 dropped the static body");
    reached = true;
    console.log("engine-dev-https: ok");
  }} else {{
    await new Promise((r) => setTimeout(r, 50));
  }}
}}
ok(reached, "dev TLS server never answered");
"#,
        port = port,
        ca = js_string(&issued.ca),
    );
    std::fs::write(&client_entry, client_source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap())
        .expect("dev TLS client");
    drop(server_thread);
}

#[test]
fn dev_server_serves_a_static_tree() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-dev-serve");
    let site = dir.join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "<h1>dev</h1>").unwrap();
    let port = free_port();

    let server_entry = dir.join("server.mjs");
    let server_source = format!(
        r#"
import {{ createDevServer }} from "rt:dev";
await createDevServer({{ root: {root}, host: "127.0.0.1", port: {port} }});
"#,
        root = js_string(site.to_str().unwrap()),
        port = port,
    );
    std::fs::write(&server_entry, server_source).unwrap();

    let server_root = root.clone();
    let server_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&server_root);
        let _ = rt.run_auto(server_entry.to_str().unwrap());
    });

    let client_entry = dir.join("client.mjs");
    let client_source = format!(
        r#"
import {{ fetch }} from "rt:std";
const ok = (value, message) => {{ if (!value) throw new Error(message) }};
let reached = false;
const deadline = Date.now() + 8000;
while (Date.now() < deadline && !reached) {{
  const response = await fetch("http://127.0.0.1:{port}/").catch(() => null);
  if (response?.status === 200) {{
    const body = await response.text();
    ok(body.includes("<h1>dev</h1>"), "wrong static body");
    reached = true;
    console.log("engine-dev-serve: ok");
  }} else {{
    await new Promise((r) => setTimeout(r, 50));
  }}
}}
ok(reached, "dev server never answered");
"#,
        port = port,
    );
    std::fs::write(&client_entry, client_source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(client_entry.to_str().unwrap()).expect("dev client");
    drop(server_thread);
}
