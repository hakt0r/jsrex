use super::*;

/// Like [`read_until`], but a missing needle is a named phase failure within
/// [`BOUND`] instead of a silently short read.
pub(crate) async fn read_until_within<S: AsyncRead + Unpin>(
    stream: &mut S,
    needle: &str,
    phase: &str,
) -> String {
    let start = std::time::Instant::now();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while start.elapsed() < BOUND {
        match tokio::time::timeout(Duration::from_millis(200), stream.read(&mut chunk)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&buf).contains(needle) {
                    return String::from_utf8_lossy(&buf).into_owned();
                }
            }
            _ => {}
        }
    }
    panic!(
        "{phase}: never saw {needle:?} within {BOUND:?}; got {:?}",
        String::from_utf8_lossy(&buf)
    );
}


/// TLS/HTTP/1.1: a `ReadableStream` response from an `rt:http` handler is sent
/// as a chunked body after a real response head, not as a headless second write.
#[test]
pub(crate) fn https_h1_streaming_response_has_a_chunked_head() {
    let dir = std::env::temp_dir().join("jsrex-engine-https-stream-head");
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();

    let entry = dir.join("stream_server.mjs");
    std::fs::write(
        &entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";

const encode = (text) => new TextEncoder().encode(text)
serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response(
    new ReadableStream({{
      start(controller) {{
        controller.enqueue(encode("data: first\n\n"))
        controller.enqueue(encode("data: second\n\n"))
        controller.close()
      }},
    }}),
    {{ status: 201, headers: {{ "content-type": "text/event-stream", "x-test": "yes" }} }},
  ),
);
"#,
            port = port,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
        ),
    )
    .unwrap();
    spawn_module(entry);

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
        let tcp = loop {
            match TcpStream::connect(("127.0.0.1", port)).await {
                Ok(tcp) => break tcp,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        let name = ServerName::try_from("localhost").expect("server name");
        let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
        tls.write_all(
            b"POST /stream HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nhello",
        )
        .await
        .expect("stream request");
        read_until(&mut tls, "data: second").await
    });

    let lower = response.to_ascii_lowercase();
    assert!(
        response.starts_with("HTTP/1.1 201"),
        "missing response head:\n{response}"
    );
    assert!(
        lower.contains("transfer-encoding: chunked"),
        "not a chunked response:\n{response}"
    );
    assert!(
        response.contains("x-test: yes"),
        "missing custom header:\n{response}"
    );
    assert!(
        response.contains("data: first") && response.contains("data: second"),
        "streamed frames missing:\n{response}"
    );
}


/// More concurrent TLS connections than the per-connection slot arenas used to
/// hold: every one must complete a handshake and stay served.
#[test]
pub(crate) fn https_serves_more_than_256_concurrent_connections() {
    const CONNS: usize = 300;

    let dir = std::env::temp_dir().join(format!("jsrex-engine-https-many-{}", free_port()));
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();

    let entry = dir.join("many_server.mjs");
    std::fs::write(
        &entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response("pong"),
);
"#,
            port = port,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
        ),
    )
    .unwrap();
    spawn_module(entry);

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
    let responses = runtime.block_on(async move {
        let mut tls = Vec::with_capacity(CONNS);
        for _ in 0..CONNS {
            let tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            let name = ServerName::try_from("localhost").expect("server name");
            tls.push(connector.connect(name, tcp).await.expect("tls handshake"));
        }
        let mut served = 0;
        for stream in &mut tls {
            stream
                .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .await
                .expect("request");
            if read_until(stream, "pong").await.contains("HTTP/1.1 200") {
                served += 1;
            }
        }
        served
    });

    assert_eq!(
        responses, CONNS,
        "every live TLS connection must be answered"
    );
}


/// A broken peer must never mute the listener. Peers that speak garbage from
/// the first byte, and peers that complete a handshake and then send a corrupt
/// record, stay connected while healthy clients are still answered — on every
/// new connection, not just the first one after the failure.
#[test]
pub(crate) fn poisoned_tls_peers_do_not_mute_the_https_listener() {
    let dir = std::env::temp_dir().join(format!("jsrex-engine-https-poison-{}", free_port()));
    std::fs::create_dir_all(&dir).unwrap();
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
            .expect("generate cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let cert_der = certified.cert.der().clone();
    let port = free_port();

    let entry = dir.join("poison_server.mjs");
    std::fs::write(
        &entry,
        format!(
            r#"
import {{ serve, Response }} from "rt:http";

serve(
  {{ host: "127.0.0.1", port: {port}, tls: {{ cert: {cert}, key: {key} }} }},
  () => new Response("pong"),
);
"#,
            port = port,
            cert = js_string(&cert_pem),
            key = js_string(&key_pem),
        ),
    )
    .unwrap();
    spawn_module(entry);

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
    runtime.block_on(async move {
        // Garbage record headers: valid length, impossible TLS version.
        let mut poisoned = Vec::new();
        for _ in 0..6 {
            let mut tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            tcp.write_all(&[
                0x16, 0x03, 0x09, 0x00, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            ])
            .await
            .expect("garbage");
            poisoned.push(tcp);
        }

        // A real handshake, then ciphertext rustls cannot decrypt.
        for _ in 0..3 {
            let tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            let name = ServerName::try_from("localhost").expect("server name");
            let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
            tls.get_mut()
                .0
                .write_all(&[
                    0x17, 0x03, 0x03, 0x00, 0x08, b'j', b'u', b'n', b'k', b'!', b'!', b'!', b'!',
                ])
                .await
                .expect("corrupt record");
            poisoned.push(tls.into_inner().0);
        }

        tokio::time::sleep(Duration::from_millis(100)).await;

        for round in 0..3 {
            let tcp = loop {
                match TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(tcp) => break tcp,
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            };
            let name = ServerName::try_from("localhost").expect("server name");
            let mut tls = connector.connect(name, tcp).await.expect("tls handshake");
            tls.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .await
                .expect("request");
            let response = read_until(&mut tls, "pong").await;
            assert!(
                response.contains("HTTP/1.1 200"),
                "healthy client muted after poison (round {round}):\n{response}"
            );
        }

        drop(poisoned);
    });
}
