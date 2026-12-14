use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rt_core::Runtime;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::rustls::{
    self as rs,
    pki_types::{CertificateDer, ServerName},
};
use tokio_rustls::TlsConnector;

use super::support::{free_port, js_string, repo_root};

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

fn client_config(cert_der: CertificateDer<'static>) -> rs::ClientConfig {
    let mut roots = rs::RootCertStore::empty();
    roots.add(cert_der).expect("trust test cert");
    let mut config =
        rs::ClientConfig::builder_with_provider(Arc::new(rs::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config
}

/// An upgraded `wss` connection moves to another runtime on the state plane: the
/// rustls session and the frame assembler (plus deflate state) move with it, and
/// B's `server.adopted()` yields a live `ServerWebSocket` on the same socket.
#[test]
fn upgraded_wss_connection_moves_between_runtimes() {
    let dir = std::env::temp_dir().join("jsrex-engine-https-ws-handoff");
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();
    let channel = format!("jsrex-wss-handoff-{port}-{}", std::process::id());

    let a_entry = dir.join("ws_handoff_a.mjs");
    std::fs::write(
        &a_entry,
        format!(
            r#"
import {{ serve, Response, upgrade }} from "rt:http";
const server = serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  (req) => {{
    const ws = upgrade(req);
    if (!ws) return new Response("not-a-websocket");
    setTimeout(() => server.passConnection(req.connId, {channel:?}), 200);
    return ws.response;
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

    let b_entry = dir.join("ws_handoff_b.mjs");
    std::fs::write(
        &b_entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";
const server = serve(
  {{ adoptTls: {channel:?}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response("unexpected-http"),
);
(async () => {{
  for await (const ws of server.adopted()) {{
    for await (const frame of ws.frames()) {{
      if (frame.type === "text") await ws.send("echo:" + frame.data);
    }}
  }}
}})();
"#,
            channel = channel,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
        ),
    )
    .unwrap();

    spawn_module(a_entry);
    spawn_module(b_entry);

    let connector = TlsConnector::from(Arc::new(client_config(cert_der)));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let response = runtime.block_on(async move {
        let tcp = loop {
            match TcpStream::connect(("127.0.0.1", port)).await {
                Ok(tcp) => break tcp,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let name = ServerName::try_from("localhost").expect("server name");
        let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
        let handshake = concat!(
            "GET /ws HTTP/1.1\r\n",
            "Host: localhost\r\n",
            "Upgrade: websocket\r\n",
            "Connection: Upgrade\r\n",
            "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n",
            "Sec-WebSocket-Version: 13\r\n\r\n"
        );
        tls.write_all(handshake.as_bytes())
            .await
            .expect("upgrade request");
        let accepted = read_until(&mut tls, "\r\n\r\n").await;
        assert!(
            accepted.starts_with("HTTP/1.1 101"),
            "upgrade answered: {accepted}"
        );
        tokio::time::sleep(Duration::from_millis(600)).await;
        let frame = [0x81u8, 0x84, 0, 0, 0, 0, b'p', b'i', b'n', b'g'];
        tls.write_all(&frame).await.expect("client text frame");
        read_until(&mut tls, "echo:ping").await
    });

    assert!(
        response.contains("echo:ping"),
        "B echoed the adopted socket: {response}"
    );
}
