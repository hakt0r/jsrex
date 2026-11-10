use std::io;
use std::net::SocketAddr;
use std::sync::Arc;

use rt_http_common::arena::{PLAIN_COUNT, TX_COUNT};
use rt_http_common::tls::{
    CertIdentity, CertResolver, ClientAuth, ClientAuthMode, ServerConfig, DEFAULT_BUFFER_LIMIT,
};

/// How a server listens and the certificate it presents. TLS is the default;
/// [`plaintext`](Self::plaintext) yields a cleartext listener that speaks
/// prior-knowledge h2c and HTTP/1.1.
#[derive(Clone)]
pub struct ServeConfig {
    pub bind: SocketAddr,
    pub backlog: i32,
    /// SNI-selected identities (exact and wildcard DNS names).
    identities: Vec<CertIdentity>,
    /// Default identity, used when no SNI name matches (or no SNI is sent).
    default: Option<CertIdentity>,
    /// Serve cleartext (no TLS): h2c by prior knowledge, HTTP/1.1 otherwise.
    plaintext: bool,
    /// Optional client-certificate verification (mTLS).
    client_auth: Option<ClientAuth>,
    /// Plaintext bytes rustls may buffer per connection before backpressure.
    tls_buffer_limit: usize,
    /// Plaintext arena slots: one per live connection.
    arena_plain: usize,
    /// Ciphertext transmit arena slots: one per live connection.
    arena_tx: usize,
    /// Bind with `SO_REUSEPORT` so several processes share one listener.
    pub(crate) reuse_port: bool,
    /// Move the TLS record layer into the kernel. `None` follows the process
    /// default (kernel TLS when the host supports it); `Some` pins this
    /// listener.
    pub(crate) ktls: Option<bool>,
}

impl ServeConfig {
    /// Listen on `127.0.0.1:<port>`.
    pub fn on_port(port: u16) -> Self {
        Self::on_addr(SocketAddr::from(([127, 0, 0, 1], port)))
    }

    /// Listen on an explicit TCP address.
    pub fn on_addr(addr: SocketAddr) -> Self {
        Self {
            bind: addr,
            backlog: 1024,
            identities: Vec::new(),
            default: None,
            plaintext: false,
            client_auth: None,
            tls_buffer_limit: DEFAULT_BUFFER_LIMIT,
            arena_plain: PLAIN_COUNT,
            arena_tx: TX_COUNT,
            reuse_port: false,
            ktls: None,
        }
    }

    /// Serve cleartext: no TLS. A connection whose first bytes are the HTTP/2
    /// connection preface is driven by the `h2` state machine; non-preface
    /// traffic stays HTTP/1.1. Certificates are ignored in this mode.
    pub fn plaintext(mut self) -> Self {
        self.plaintext = true;
        self
    }

    /// Attach the PEM-encoded certificate chain and private key.
    ///
    /// This is the **default** identity: with no [`tls_identities`](Self::tls_identities)
    /// it is the server's single certificate; with them it is presented whenever
    /// no SNI name matches.
    pub fn tls(mut self, cert_pem: impl Into<Vec<u8>>, key_pem: impl Into<Vec<u8>>) -> Self {
        self.default = Some(CertIdentity::new(Vec::<String>::new(), cert_pem, key_pem));
        self
    }

    /// Set the default identity explicitly (alias of [`tls`](Self::tls)).
    pub fn tls_default(
        mut self,
        cert_pem: impl Into<Vec<u8>>,
        key_pem: impl Into<Vec<u8>>,
    ) -> Self {
        self.default = Some(CertIdentity::new(Vec::<String>::new(), cert_pem, key_pem));
        self
    }

    /// Set the default identity from files (re-read on reload).
    pub fn tls_default_files(
        mut self,
        cert_path: impl Into<std::path::PathBuf>,
        key_path: impl Into<std::path::PathBuf>,
    ) -> io::Result<Self> {
        self.default = Some(CertIdentity::from_files(
            Vec::<String>::new(),
            cert_path,
            key_path,
        )?);
        Ok(self)
    }

    /// Add SNI-selected identities: each is presented when the client's
    /// requested hostname matches one of its `names`.
    pub fn tls_identities(mut self, identities: Vec<CertIdentity>) -> Self {
        self.identities = identities;
        self
    }

    /// Require (or accept) client certificates signed by the CA bundle `ca_pem`.
    pub fn client_auth(mut self, ca_pem: impl Into<Vec<u8>>, mode: ClientAuthMode) -> Self {
        self.client_auth = Some(ClientAuth::new(ca_pem, mode));
        self
    }

    /// Bind with `SO_REUSEPORT`, joining a kernel-balanced accept group.
    pub fn reuse_port(mut self, reuse_port: bool) -> Self {
        self.reuse_port = reuse_port;
        self
    }

    /// Move the TLS record layer into the kernel (kTLS) for this listener, or
    /// pin userspace rustls. `None` follows the process-wide default
    /// (`config.json` `tls.ktls: false` opts out). A host without the `tls`
    /// ULP stays on rustls either way.
    pub fn ktls(mut self, enabled: bool) -> Self {
        self.ktls = Some(enabled);
        self
    }

    /// Override the `listen(2)` backlog.
    pub fn backlog(mut self, backlog: i32) -> Self {
        self.backlog = backlog;
        self
    }

    /// Set the plaintext bytes rustls may buffer per connection. Lower values
    /// apply backpressure sooner; higher values trade memory for throughput.
    pub fn tls_buffer_limit(mut self, bytes: usize) -> Self {
        self.tls_buffer_limit = bytes;
        self
    }

    /// Set the plaintext and ciphertext-transmit arena slot counts for this
    /// listener. Each live connection holds one of each; a connection arriving
    /// when either pool is empty is closed rather than corrupting state.
    pub fn arena_slots(mut self, plain: usize, tx: usize) -> Self {
        self.arena_plain = plain.max(1);
        self.arena_tx = tx.max(1);
        self
    }

    pub(crate) fn buffer_limit(&self) -> usize {
        self.tls_buffer_limit
    }

    pub(crate) fn arena_slots_count(&self) -> (usize, usize) {
        (self.arena_plain, self.arena_tx)
    }

    /// The configured identities (for [`Server::reload`](super::Server::reload)).
    pub fn identities(&self) -> &[CertIdentity] {
        &self.identities
    }

    /// The configured default identity, if any.
    pub fn default_identity(&self) -> Option<&CertIdentity> {
        self.default.as_ref()
    }

    pub(crate) fn build(&self) -> io::Result<Option<(ServerConfig, Arc<CertResolver>)>> {
        if self.plaintext {
            return Ok(None);
        }
        let resolver = Arc::new(CertResolver::new(&self.identities, self.default.as_ref())?);
        let config = rt_http_common::tls::server_config_resolver_with_client_auth(
            Arc::clone(&resolver),
            self.client_auth.as_ref(),
        )?;
        Ok(Some((config, resolver)))
    }
}
