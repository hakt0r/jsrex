//! TLS core (ADR-0001): `rustls` configuration plus the transport-agnostic glue
//! that drives the rustls state machine on top of `rt-ring` reads and writes.
//!
//! `rustls` is a byte-stream state machine; it never owns the socket. The
//! [`TlsConn`] wrapper exposes exactly the four moves a caller needs —
//! `read_tls`/`process_new_packets` to consume ciphertext, `read` to pull
//! decrypted plaintext, `write`/`write_tls` to produce ciphertext — and the
//! [`CipherIn`]/[`CipherOut`] adapters connect those to arenas.
//!
//! # Copies (the honest ledger)
//!
//! rustls owns its own record buffers, so two copies are inherent to TLS and
//! live *inside* the crypto boundary, never on the kernel↔JS path:
//!
//! * **RX ciphertext** — the kernel fills a receive-arena slot (zero-copy); the
//!   `read_tls` adapter hands those bytes to rustls, which copies them into its
//!   deframer. Unavoidable without patching rustls. **Decryption lands in a
//!   plaintext arena slot**, which is what JS observes — that leg is zero-copy.
//! * **TX ciphertext** — rustls encrypts into its own record buffer; the
//!   `write_tls` adapter copies that record into the transmit arena. The kernel
//!   then sends straight from the arena (zero-copy TX). Unavoidable for the same
//!   reason.
//!
//! So: **no plaintext payload byte is copied between the kernel and a
//! JS-observable view**, and the TX path presents arena bytes to the kernel in
//! place. The remaining copies are ciphertext shuffles inside rustls.
//!
//! After the handshake, [`ktls`] moves the record layer into the kernel when the
//! host supports it, which removes both ciphertext copies and the rustls record
//! buffers from the steady-state path; rustls stays the fallback.

use std::io;
use std::sync::Arc;

mod client_auth;
mod conn;
mod identity;
pub mod ktls;
mod stream;
mod tickets;

pub use client_auth::{ClientAuth, ClientAuthMode};
pub use conn::TlsConn;
pub use conn::DEFAULT_BUFFER_LIMIT;
pub use identity::{CertIdentity, CertResolver, IdentitySource};
pub use stream::{CipherIn, CipherOut};

/// Whether the kernel can take over the record layer on this host.
///
/// The kernel record layer is enabled by default and installed adaptively: a
/// connection stays on userspace rustls until it sees a large body or response,
/// where the kernel's per-record handling pays for its syscalls. A host without
/// the `tls` ULP silently stays on rustls. `config.json` `tls.ktls: false`
/// disables it entirely; `tls.ktls: "eager"` installs at handshake instead of
/// waiting for a large transfer.
pub fn ktls_available() -> bool {
    if matches!(
        rt_paths::string(&["tls", "ktls"]).as_deref(),
        Some("0") | Some("false") | Some("off")
    ) {
        return false;
    }
    ktls::available()
}

/// Whether to install kTLS at handshake rather than on the first large transfer.
pub fn ktls_eager() -> bool {
    matches!(
        rt_paths::string(&["tls", "ktls"]).as_deref(),
        Some("1") | Some("eager") | Some("true") | Some("on")
    )
}

/// A shared, immutable server configuration.
pub type ServerConfig = Arc<rustls::ServerConfig>;
/// A shared, immutable client configuration.
pub type ClientConfig = Arc<rustls::ClientConfig>;

/// The crypto provider used throughout: the `aws-lc-rs` backend (OpenSSL-derived
/// RSA/ECDHE, ~2x `ring`'s RSA signing speed).
pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider
        .cipher_suites
        .sort_by_key(|suite| suite_rank(suite.suite()));
    Arc::new(provider)
}

/// Build a `ServerConfig` whose certificate `resolver` chooses per handshake.
///
/// ALPN advertises `h2` then `http/1.1`, so an HTTP/2 client gets `h2` and
/// everyone else falls back to HTTP/1.1.
pub fn server_config_resolver(resolver: Arc<CertResolver>) -> io::Result<ServerConfig> {
    server_config_resolver_with_client_auth(resolver, None)
}

/// Build a `ServerConfig` with an optional client-certificate verifier.
///
/// The verifier lives on the config, so swapping SNI identities through the
/// resolver leaves client authentication intact.
pub fn server_config_resolver_with_client_auth(
    resolver: Arc<CertResolver>,
    client_auth: Option<&ClientAuth>,
) -> io::Result<ServerConfig> {
    let builder = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(versions_error)?;
    let builder = match client_auth {
        Some(auth) => builder.with_client_cert_verifier(auth.verifier()?),
        None => builder.with_no_client_auth(),
    };
    let mut config = builder.with_cert_resolver(resolver);
    if let Some(ticketer) = shared_ticketer() {
        config.ticketer = ticketer;
    }
    config.enable_secret_extraction = true;
    config.alpn_protocols = vec![
        crate::http2::ALPN_H2.to_vec(),
        crate::http2::ALPN_HTTP11.to_vec(),
    ];
    Ok(Arc::new(config))
}

/// AES-128-GCM first: it is the cheapest AES-NI suite to hand to the kernel,
/// and TLS 1.3 clients offer it by default.
fn suite_rank(suite: rustls::CipherSuite) -> u8 {
    use rustls::CipherSuite::*;
    match suite {
        TLS13_AES_128_GCM_SHA256 => 0,
        TLS13_AES_256_GCM_SHA384 => 1,
        TLS13_CHACHA20_POLY1305_SHA256 => 2,
        TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256 | TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256 => 3,
        TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384 | TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384 => 4,
        TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
        | TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256 => 5,
        _ => u8::MAX,
    }
}

/// One ticket key for every server config in the process. With a config per
/// worker runtime, a client that lands on another thread could not resume its
/// session; sharing the key makes resumption thread-independent.
fn shared_ticketer() -> Option<Arc<dyn rustls::server::ProducesTickets>> {
    static TICKETER: std::sync::OnceLock<Option<Arc<dyn rustls::server::ProducesTickets>>> =
        std::sync::OnceLock::new();
    TICKETER
        .get_or_init(|| {
            tickets::from_config().or_else(|| rustls::crypto::aws_lc_rs::Ticketer::new().ok())
        })
        .clone()
}

fn versions_error(e: rustls::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("rt-http: TLS versions: {e}"),
    )
}

/// Build a server config from PEM-encoded certificate chain and private key.
///
/// This single-certificate form is the **default** identity: it is presented for
/// every connection, regardless of SNI. See [`server_config_multi`] for
/// hostname-selected certificates.
pub fn server_config(cert_pem: &[u8], key_pem: &[u8]) -> io::Result<ServerConfig> {
    let default = CertIdentity::new(Vec::<String>::new(), cert_pem, key_pem);
    server_config_multi(&[], Some(&default))
}

/// Build a server config with **SNI-selected** certificates (no reload handle).
///
/// `identities` are matched by the client's requested server name (exact, then
/// wildcard); when none matches — or the client sends no SNI — the `default`
/// identity is presented. If `default` is `None` the first identity doubles as
/// the default. With no identities at all, `default` is required and every name
/// receives it.
pub fn server_config_multi(
    identities: &[CertIdentity],
    default: Option<&CertIdentity>,
) -> io::Result<ServerConfig> {
    let resolver = Arc::new(CertResolver::new(identities, default)?);
    server_config_resolver(resolver)
}

/// A client config trusting the Mozilla root store (`webpki-roots`).
pub fn client_config() -> ClientConfig {
    client_config_from_root_store(mozilla_roots())
}

/// A client config offering only HTTP/1.1 in ALPN.
///
/// `wss://` has no HTTP/2 mapping here, so the WebSocket client must not let the
/// server negotiate `h2` (that would route the upgrade request to the h2 driver).
pub fn client_config_http1() -> ClientConfig {
    client_config_from_root_store_http1(mozilla_roots())
}

/// A client config trusting only the PEM-encoded roots in `ca_pem` (used by
/// tests and by `fetch`'s optional `caCert`).
pub fn client_config_with_ca_pem(ca_pem: &[u8]) -> io::Result<ClientConfig> {
    Ok(client_config_from_root_store(roots_from_pem(ca_pem)?))
}

/// Trust only `ca_pem`'s roots and offer only HTTP/1.1 in ALPN (for `wss://`).
pub fn client_config_with_ca_pem_http1(ca_pem: &[u8]) -> io::Result<ClientConfig> {
    Ok(client_config_from_root_store_http1(roots_from_pem(ca_pem)?))
}

/// A client config from an explicit root store.
///
/// ALPN advertises `h2` then `http/1.1`, so the client speaks HTTP/2 when the
/// server negotiates it and falls back to HTTP/1.1 otherwise.
pub fn client_config_from_root_store(roots: rustls::RootCertStore) -> ClientConfig {
    client_config_alpn(roots, &[crate::http2::ALPN_H2, crate::http2::ALPN_HTTP11])
}

/// A client config from an explicit root store, offering only HTTP/1.1 (`wss://`).
pub fn client_config_from_root_store_http1(roots: rustls::RootCertStore) -> ClientConfig {
    client_config_alpn(roots, &[crate::http2::ALPN_HTTP11])
}

fn client_config_alpn(roots: rustls::RootCertStore, alpn: &[&[u8]]) -> ClientConfig {
    let mut config = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("ring provider supports the default protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Arc::new(config)
}

fn mozilla_roots() -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    roots
}

fn roots_from_pem(ca_pem: &[u8]) -> io::Result<rustls::RootCertStore> {
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_pemfile::certs(&mut &ca_pem[..]) {
        let cert = cert.map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("rt-http: CA PEM: {e}"))
        })?;
        roots.add(cert).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, format!("rt-http: CA cert: {e}"))
        })?;
    }
    if roots.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "rt-http: no CA certificates in PEM",
        ));
    }
    Ok(roots)
}
