//! QUIC/HTTP-3 endpoint configs over `rustls` (ADR-0001/0004).
//!
//! `rustls` is a transport-agnostic TLS 1.3 state machine; `quinn-proto`'s QUIC
//! crypto layer wraps it. The ALPN protocol is always `h3`. This is the only
//! place a `rustls` config is built — never a `quinn`/tokio socket.

use std::io::{self, Cursor};
use std::sync::Arc;
use std::time::Duration;

use quinn_proto::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn_proto::{ClientConfig as QuicClient, IdleTimeout, ServerConfig as QuicServer, VarInt};

/// ALPN protocol id for HTTP/3 (RFC 9114 §3.1).
pub(crate) const ALPN_H3: &[u8] = b"h3";

/// Build a QUIC server config from a PEM certificate chain and private key.
pub(crate) fn server(
    cert_pem: &[u8],
    key_pem: &[u8],
    resolver: Option<Arc<dyn rustls::server::ResolvesServerCert>>,
    max_concurrent_streams: u32,
    idle_timeout: Duration,
    zero_rtt: bool,
) -> io::Result<QuicServer> {
    let builder = rustls::ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .with_no_client_auth();
    let mut tls = match resolver {
        Some(resolver) => builder.with_cert_resolver(resolver),
        None => {
            let certs = rustls_pemfile::certs(&mut Cursor::new(cert_pem))
                .collect::<Result<Vec<_>, _>>()
                .map_err(invalid)?;
            let key = rustls_pemfile::private_key(&mut Cursor::new(key_pem))
                .map_err(invalid)?
                .ok_or_else(|| invalid("rt-quic: no private key in PEM"))?;
            builder.with_single_cert(certs, key).map_err(invalid)?
        }
    };
    tls.alpn_protocols = vec![ALPN_H3.to_vec()];
    tls.max_early_data_size = if zero_rtt { u32::MAX } else { 0 };
    let crypto = QuicServerConfig::try_from(tls).map_err(invalid)?;
    let mut config = QuicServer::with_crypto(Arc::new(crypto));
    config.transport_config(Arc::new(transport(max_concurrent_streams, idle_timeout)?));
    Ok(config)
}

fn transport(
    max_concurrent_streams: u32,
    idle_timeout: Duration,
) -> io::Result<quinn_proto::TransportConfig> {
    let stream_limit = max_concurrent_streams.max(1);
    let idle = IdleTimeout::try_from(idle_timeout).map_err(invalid)?;
    let mut transport = quinn_proto::TransportConfig::default();
    transport
        .max_concurrent_bidi_streams(VarInt::from_u32(stream_limit))
        .max_idle_timeout(Some(idle));
    Ok(transport)
}

/// Build a reusable QUIC client TLS config. The returned `Arc` holds rustls's
/// in-memory session cache, so reusing it across connections is what makes
/// session resumption and 0-RTT possible. `early_data` opts into sending 0-RTT.
pub(crate) fn client_tls(
    ca_pem: Option<&[u8]>,
    insecure: bool,
    early_data: bool,
) -> io::Result<Arc<rustls::ClientConfig>> {
    let mut tls = match insecure {
        true => insecure_tls()?,
        false => verified_tls(ca_pem)?,
    };
    tls.alpn_protocols = vec![ALPN_H3.to_vec()];
    tls.enable_early_data = early_data;
    Ok(Arc::new(tls))
}

pub(crate) fn client_config(tls: &Arc<rustls::ClientConfig>) -> io::Result<QuicClient> {
    let crypto = QuicClientConfig::try_from(Arc::clone(tls)).map_err(invalid)?;
    Ok(QuicClient::new(Arc::new(crypto)))
}

fn verified_tls(ca_pem: Option<&[u8]>) -> io::Result<rustls::ClientConfig> {
    let roots = match ca_pem {
        Some(pem) => roots_from_pem(pem)?,
        None => mozilla_roots(),
    };
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(tls)
}

fn insecure_tls() -> io::Result<rustls::ClientConfig> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyCert))
        .with_no_client_auth();
    Ok(tls)
}

fn mozilla_roots() -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    roots
}

fn roots_from_pem(ca_pem: &[u8]) -> io::Result<rustls::RootCertStore> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_pemfile::certs(&mut &ca_pem[..]) {
        roots.add(cert.map_err(invalid)?).map_err(invalid)?;
    }
    if roots.is_empty() {
        return Err(invalid("no CA certificates in PEM"));
    }
    Ok(roots)
}

// quinn-proto is built with rustls-ring, whose provider has no post-quantum groups.
#[allow(deprecated)]
fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn invalid(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("rt-quic: {e}"))
}

/// A verifier that accepts any certificate (loopback/dev only).
#[derive(Debug)]
struct AcceptAnyCert;

impl rustls::client::danger::ServerCertVerifier for AcceptAnyCert {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
