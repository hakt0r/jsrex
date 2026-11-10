//! A TLS 1.3 server restricted to `secp384r1` forces a HelloRetryRequest when
//! the client's first key share is X25519. The client must flush its second
//! ClientHello instead of waiting for a server flight that cannot arrive.

use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio_rustls::TlsAcceptor;

use rt_ring::Reactor;

use crate::client;

use super::{run, test_identity, trust_roots};

const RESPONSE: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";

#[test]
fn client_flushes_after_hello_retry() {
    let (cert_pem, key_pem) = test_identity();
    let client_config = retry_client_config(&cert_pem);

    run(async move {
        let acceptor = TlsAcceptor::from(Arc::new(server_config(&cert_pem, &key_pem)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept");
            let mut tls = acceptor.accept(stream).await.expect("server handshake");
            read_head(&mut tls).await;
            tls.write_all(RESPONSE).await.expect("write response");
            tls.flush().await.expect("flush response");
        });

        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let request = rt_net::FetchRequest::get(format!("https://localhost:{port}/hrr"));
        let response = client::fetch_with_config(&reactor, &request, client_config)
            .await
            .expect("hello-retry handshake completes");
        assert_eq!(response.status, 200, "status");
        assert_eq!(response.body_bytes(&reactor), b"ok", "body");
        server.await.expect("server task");
    });
}

fn retry_client_config(cert_pem: &str) -> crate::ClientConfig {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![
        rustls::crypto::aws_lc_rs::kx_group::X25519,
        rustls::crypto::aws_lc_rs::kx_group::SECP384R1,
    ];
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_root_certificates(trust_roots(&[cert_pem]))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(config)
}

fn server_config(cert_pem: &str, key_pem: &str) -> rustls::ServerConfig {
    let certs = rustls_pemfile::certs(&mut cert_pem.as_bytes())
        .collect::<Result<Vec<_>, _>>()
        .expect("server certificates");
    let key = rustls_pemfile::private_key(&mut key_pem.as_bytes())
        .expect("server key")
        .expect("server key present");
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::SECP384R1];
    rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .expect("single cert")
}

async fn read_head<S>(stream: &mut S)
where
    S: AsyncRead + Unpin,
{
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut byte).await.expect("read request");
        assert!(read > 0, "client closed before the request head");
        head.push(byte[0]);
    }
}
