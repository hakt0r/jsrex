use super::*;

/// A TLS connection moves from runtime A to runtime B on the state plane: A
/// answers the first keep-alive request and passes the live connection; B's
/// `serve({ adoptTls })` answers the next one on the same socket. The rustls
/// state machine (and therefore the session) moved as-is.
#[test]
pub(crate) fn tls_connection_moves_between_runtimes_on_the_state_plane() {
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
pub(crate) fn fetch_rejects_a_peer_that_closes_during_the_handshake() {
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
