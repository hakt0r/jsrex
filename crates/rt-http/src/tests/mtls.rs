use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::client;
use crate::server::{self, ServeConfig};
use crate::tls::{ClientAuthMode, ClientConfig};

use super::{identity_for, run, serve_probe, trust_roots};

/// A CA plus a client certificate it signs (PEM bundle, leaf PEM, key PEM).
fn ca_and_client() -> (String, String, String) {
    let ca_key = rcgen::KeyPair::generate().expect("ca key");
    let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("ca params");
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca = ca_params.self_signed(&ca_key).expect("ca cert");

    let client_key = rcgen::KeyPair::generate().expect("client key");
    let mut client_params =
        rcgen::CertificateParams::new(vec!["client.test".to_string()]).expect("client params");
    client_params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ClientAuth];
    let issuer = rcgen::Issuer::from_params(&ca_params, &ca_key);
    let client = client_params
        .signed_by(&client_key, &issuer)
        .expect("client cert");

    (ca.pem(), client.pem(), client_key.serialize_pem())
}

/// A client trusting `server_pem`, optionally presenting a client certificate.
fn client_config(server_pem: &str, client: Option<(&str, &str)>) -> ClientConfig {
    let builder = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("versions")
    .with_root_certificates(trust_roots(&[server_pem]));
    let config = match client {
        Some((cert_pem, key_pem)) => {
            let mut cert_reader = cert_pem.as_bytes();
            let certs = rustls_pemfile::certs(&mut cert_reader)
                .collect::<Result<Vec<_>, _>>()
                .expect("client certs");
            let mut key_reader = key_pem.as_bytes();
            let key = rustls_pemfile::private_key(&mut key_reader)
                .expect("client key PEM")
                .expect("client key");
            builder
                .with_client_auth_cert(certs, key)
                .expect("client auth cert")
        }
        None => builder.with_no_client_auth(),
    };
    Arc::new(config)
}

/// Drive one HTTPS request and return its status, or the handshake error.
fn fetch_status(addr: SocketAddr, config: ClientConfig) -> Result<u16, String> {
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let url = format!("https://localhost:{}/", addr.port());
        let request = rt_net::FetchRequest::get(&url);
        client::fetch_with_connect(&reactor, &request, config, Some(addr), Some("localhost"))
            .await
            .map(|response| response.status)
            .map_err(|e| e.to_string())
    })
}

/// `require`: an anonymous client is rejected, a CA-signed one is accepted.
#[test]
fn required_rejects_anonymous_and_accepts_a_signed_client() {
    let (server_cert, server_key) = identity_for("localhost");
    let (ca, client_cert, client_key) = ca_and_client();
    let config = ServeConfig::on_port(0)
        .tls(server_cert.clone(), server_key)
        .client_auth(ca.into_bytes(), ClientAuthMode::Required);

    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = serve_probe(config, Arc::clone(&stop));

    let anonymous = fetch_status(addr, client_config(&server_cert, None));
    assert!(
        anonymous.is_err(),
        "a client with no certificate must be rejected when required"
    );

    let signed = client_config(&server_cert, Some((&client_cert, &client_key)));
    assert_eq!(
        fetch_status(addr, signed).expect("a CA-signed client must be accepted"),
        200
    );

    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
}

/// `optional`: an anonymous client is accepted and so is a CA-signed one.
#[test]
fn optional_accepts_anonymous_and_a_signed_client() {
    let (server_cert, server_key) = identity_for("localhost");
    let (ca, client_cert, client_key) = ca_and_client();
    let config = ServeConfig::on_port(0)
        .tls(server_cert.clone(), server_key)
        .client_auth(ca.into_bytes(), ClientAuthMode::Optional);

    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = serve_probe(config, Arc::clone(&stop));

    let anonymous = fetch_status(addr, client_config(&server_cert, None));
    assert_eq!(
        anonymous.expect("a client with no certificate must be accepted when optional"),
        200
    );

    let signed = client_config(&server_cert, Some((&client_cert, &client_key)));
    assert_eq!(
        fetch_status(addr, signed).expect("a CA-signed client must be accepted"),
        200
    );

    stop.store(true, Ordering::SeqCst);
    handle.join().unwrap();
}

/// A malformed CA bundle is an error value at bind time, never a panic.
#[test]
fn a_bad_ca_is_an_error_value() {
    let (server_cert, server_key) = identity_for("localhost");
    run(async move {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let config = ServeConfig::on_port(0)
            .tls(server_cert, server_key)
            .client_auth(b"not a certificate".to_vec(), ClientAuthMode::Required);
        let error = server::serve(reactor, config, &mut signals)
            .err()
            .expect("a bad CA must fail to bind");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    });
}
