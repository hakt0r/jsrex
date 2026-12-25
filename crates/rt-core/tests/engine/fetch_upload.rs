use rt_core::Runtime;

use super::support::{
    free_port, https_identity, js_string, repo_root, run_bounded, wait_for_port,
};

const CLIENT_BODY: &str = r#"
const encode = (text) => new TextEncoder().encode(text)
const stream = () =>
  new ReadableStream({
    start(controller) {
      controller.enqueue(encode("hello "))
      controller.enqueue(encode("world"))
      controller.close()
    },
  })
"#;

fn spawn_server(tag: &str, source: String) -> std::thread::JoinHandle<()> {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("server.mjs");
    std::fs::write(&entry, source).unwrap();
    std::thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        let _ = rt.run_auto(entry.to_str().unwrap());
    })
}

#[test]
fn net_fetch_streams_a_request_body_after_registering_the_upload() {
    let port = free_port();
    let server = format!(
        r#"
import {{ serve, Response }} from "rt:std";

serve({{ host: "127.0.0.1", port: {port} }}, async (req) => {{
  const received = await req.bytes()
  return new Response(received)
}})
"#,
    );
    let _server = spawn_server("fetch-upload-net-server", server);
    wait_for_port(port, std::time::Duration::from_secs(5));

    let client = format!(
        r#"
import {{ fetch }} from "rt:std";

{body}
const res = await fetch("http://127.0.0.1:{port}/upload", {{
  method: "POST",
  body: stream(),
}})
eq(res.status, 200, "status")
eq(await res.text(), "hello world", "echoed streamed body")
console.log("engine-fetch-upload-net: ok")
"#,
        body = CLIENT_BODY,
    );
    run_bounded("fetch-upload-net", &client);
}

#[test]
fn http_fetch_streams_a_request_body_after_registering_the_upload() {
    let port = free_port();
    let (cert_pem, key_pem) = https_identity();
    let server = format!(
        r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  async (req) => {{
    const received = await req.bytes()
    return new Response(received)
  }},
)
"#,
        cert = js_string(&cert_pem),
        key = js_string(&key_pem),
    );
    let _server = spawn_server("fetch-upload-http-server", server);
    wait_for_port(port, std::time::Duration::from_secs(5));

    let client = format!(
        r#"
import {{ fetch }} from "rt:std";

const ca = {cert};
{body}
const res = await fetch("https://127.0.0.1:{port}/upload", {{
  method: "POST",
  body: stream(),
  caCert: ca,
}})
eq(res.status, 200, "status")
eq(await res.text(), "hello world", "echoed streamed body")
console.log("engine-fetch-upload-http: ok")
"#,
        cert = js_string(&cert_pem),
        body = CLIENT_BODY,
    );
    run_bounded("fetch-upload-http", &client);
}
