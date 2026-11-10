use std::io;

use super::{ClientConfig, ServerConfig};

mod unbuffered;

/// Plaintext bytes rustls may buffer for one connection before `Writer::write`
/// rejects the tail. HTTP/2 multiplexes many responses onto one connection, so
/// the server keeps the unaccepted tail and retries it on the next flush.
pub const DEFAULT_BUFFER_LIMIT: usize = 1024 * 1024;

enum Side {
    Server(Box<rustls::ServerConnection>),
    Client(Box<rustls::ClientConnection>),
    Unbuffered(Box<unbuffered::Unbuffered>),
}

/// A live rustls connection, uniform over the server and client roles.
///
/// The buffered server and client types share the `ConnectionCommon` API;
/// kTLS hosts use the unbuffered server state machine instead, because rustls
/// only extracts a kernel connection from that type.
pub struct TlsConn {
    side: Side,
    /// `process_new_packets` returned a fatal error. rustls has queued its alert
    /// and will answer every further call with the same error, so the caller must
    /// stop feeding the connection and close it instead.
    failed: bool,
}

impl TlsConn {
    /// A server-side connection.
    pub fn server(
        config: ServerConfig,
        buffer_limit: usize,
        ktls: bool,
    ) -> io::Result<Self> {
        if ktls {
            return unbuffered::Unbuffered::new(config).map(|conn| Self {
                side: Side::Unbuffered(Box::new(conn)),
                failed: false,
            });
        }
        let mut conn = rustls::ServerConnection::new(config).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt-http: server TLS: {e}"),
            )
        })?;
        conn.set_buffer_limit(Some(buffer_limit));
        Ok(Self {
            side: Side::Server(Box::new(conn)),
            failed: false,
        })
    }

    /// A client-side connection to `server_name` (SNI + certificate match).
    pub fn client(
        config: ClientConfig,
        server_name: rustls::pki_types::ServerName<'static>,
    ) -> io::Result<Self> {
        let conn = rustls::ClientConnection::new(config, server_name).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt-http: client TLS: {e}"),
            )
        })?;
        Ok(Self {
            side: Side::Client(Box::new(conn)),
            failed: false,
        })
    }

    /// Feed ciphertext to rustls. Returns bytes read (`0` == the peer closed the
    /// transport), or `WouldBlock` when `rd` has no more bytes right now.
    pub fn read_tls(&mut self, rd: &mut dyn io::Read) -> io::Result<usize> {
        match &mut self.side {
            Side::Server(conn) => conn.read_tls(rd),
            Side::Client(conn) => conn.read_tls(rd),
            Side::Unbuffered(conn) => conn.read_tls(rd),
        }
    }

    /// Decrypt whatever records are now complete.
    pub fn process_new_packets(&mut self) -> Result<(), rustls::Error> {
        let result = match &mut self.side {
            Side::Server(conn) => conn.process_new_packets().map(|_| ()),
            Side::Client(conn) => conn.process_new_packets().map(|_| ()),
            Side::Unbuffered(conn) => conn.process_new_packets(),
        };
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    /// Whether rustls has raised a fatal error on this connection. A failed
    /// connection must not be driven again: the record layer is dead and the
    /// only outstanding byte is the fatal alert already queued for the peer.
    pub fn is_failed(&self) -> bool {
        self.failed
            || match &self.side {
                Side::Unbuffered(conn) => conn.is_failed(),
                _ => false,
            }
    }

    /// Copy decrypted plaintext out of rustls into `buf`. `WouldBlock` when there
    /// is none buffered.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::io::Read;
        match &mut self.side {
            Side::Server(conn) => conn.reader().read(buf),
            Side::Client(conn) => conn.reader().read(buf),
            Side::Unbuffered(conn) => conn.read(buf),
        }
    }

    /// Queue plaintext for encryption.
    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        use std::io::Write;
        match &mut self.side {
            Side::Server(conn) => conn.writer().write(buf),
            Side::Client(conn) => conn.writer().write(buf),
            Side::Unbuffered(conn) => conn.write(buf),
        }
    }

    /// Drain pending records through `wr`.
    pub fn write_tls(&mut self, wr: &mut dyn io::Write) -> io::Result<usize> {
        match &mut self.side {
            Side::Server(conn) => conn.write_tls(wr),
            Side::Client(conn) => conn.write_tls(wr),
            Side::Unbuffered(conn) => conn.write_tls(wr),
        }
    }

    pub fn is_handshaking(&self) -> bool {
        match &self.side {
            Side::Server(conn) => conn.is_handshaking(),
            Side::Client(conn) => conn.is_handshaking(),
            Side::Unbuffered(conn) => conn.is_handshaking(),
        }
    }

    pub fn wants_write(&self) -> bool {
        match &self.side {
            Side::Server(conn) => conn.wants_write(),
            Side::Client(conn) => conn.wants_write(),
            Side::Unbuffered(conn) => conn.wants_write(),
        }
    }

    /// The peer's certificate chain (DER), once the handshake has run.
    pub fn peer_certificates(&self) -> Option<Vec<Vec<u8>>> {
        match &self.side {
            Side::Server(conn) => cert_chain(conn.peer_certificates()),
            Side::Client(conn) => cert_chain(conn.peer_certificates()),
            Side::Unbuffered(conn) => conn.peer_certificates(),
        }
    }

    /// The ALPN protocol negotiated for this connection, once the handshake has
    /// run (`b"h2"` or `b"http/1.1"`, or `None`).
    pub fn alpn_protocol(&self) -> Option<Vec<u8>> {
        match &self.side {
            Side::Server(conn) => conn.alpn_protocol().map(|p| p.to_vec()),
            Side::Client(conn) => conn.alpn_protocol().map(|p| p.to_vec()),
            Side::Unbuffered(conn) => conn.alpn_protocol(),
        }
    }

    /// The negotiated protocol version, once the handshake has run.
    pub fn protocol_version(&self) -> Option<rustls::ProtocolVersion> {
        match &self.side {
            Side::Server(conn) => conn.protocol_version(),
            Side::Client(conn) => conn.protocol_version(),
            Side::Unbuffered(conn) => conn.protocol_version(),
        }
    }

    /// The negotiated cipher suite, once the handshake has run.
    pub fn negotiated_cipher_suite(&self) -> Option<rustls::SupportedCipherSuite> {
        match &self.side {
            Side::Server(conn) => conn.negotiated_cipher_suite(),
            Side::Client(conn) => conn.negotiated_cipher_suite(),
            Side::Unbuffered(conn) => conn.negotiated_cipher_suite(),
        }
    }

    /// Whether the record layer can be handed to the kernel right now.
    pub fn ready_for_kernel(&self) -> bool {
        match &self.side {
            Side::Unbuffered(conn) => conn.ready_for_kernel(),
            _ => false,
        }
    }

    /// Consume the connection's traffic keys and keep rustls's kernel state for
    /// key updates. The returned connection is a plaintext passthrough.
    pub fn into_kernel_secrets(
        self,
    ) -> Result<(rustls::ExtractedSecrets, Self), rustls::Error> {
        match self.side {
            Side::Unbuffered(conn) => {
                let (secrets, conn) = conn.into_kernel()?;
                Ok((
                    secrets,
                    Self {
                        side: Side::Unbuffered(Box::new(conn)),
                        failed: false,
                    },
                ))
            }
            _ => Err(rustls::Error::General(
                "rt-http: kernel TLS requires an unbuffered connection".into(),
            )),
        }
    }

    /// Derive the next TLS 1.3 transmit secret (`0` is the new sequence number).
    #[allow(dead_code)]
    pub fn update_tx_secret(
        &mut self,
    ) -> Result<(u64, rustls::ConnectionTrafficSecrets), rustls::Error> {
        match &mut self.side {
            Side::Unbuffered(conn) => conn.update_tx_secret(),
            _ => Err(kernel_only()),
        }
    }

    /// Derive the next TLS 1.3 receive secret (`0` is the new sequence number).
    #[allow(dead_code)]
    pub fn update_rx_secret(
        &mut self,
    ) -> Result<(u64, rustls::ConnectionTrafficSecrets), rustls::Error> {
        match &mut self.side {
            Side::Unbuffered(conn) => conn.update_rx_secret(),
            _ => Err(kernel_only()),
        }
    }
}

fn cert_chain(certs: Option<&[rustls::pki_types::CertificateDer<'_>]>) -> Option<Vec<Vec<u8>>> {
    certs.map(|certs| certs.iter().map(|der| der.as_ref().to_vec()).collect())
}

fn kernel_only() -> rustls::Error {
    rustls::Error::General("rt-http: key updates require a kernel TLS connection".into())
}

impl std::fmt::Debug for TlsConn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TlsConn")
            .field("handshaking", &self.is_handshaking())
            .field("wants_write", &self.wants_write())
            .field("failed", &self.is_failed())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> TlsConn {
        let config = crate::tls::client_config_from_root_store(rustls::RootCertStore::empty());
        let name = rustls::pki_types::ServerName::try_from("localhost").expect("server name");
        TlsConn::client(config, name).expect("client connection")
    }

    fn garbage_record() -> Vec<u8> {
        vec![0x63, 0x03, 0x03, 0x00, 0x01, 0x00]
    }

    /// The client half of the fatal-alert contract: a client session that feeds
    /// a bad record, keeps driving, and flushes twice must emit exactly one
    /// alert. rustls's buffered connection stashes the error in its state, but
    /// nothing pinned that down for the client role before.
    #[test]
    fn a_client_fatal_record_is_not_processed_twice() {
        let mut conn = client();
        let mut wire = Vec::new();
        conn.write_tls(&mut wire).expect("send the client hello");
        assert!(conn.is_handshaking(), "the handshake is still open");
        wire.clear();

        conn.read_tls(&mut &garbage_record()[..]).expect("read");
        assert!(
            conn.process_new_packets().is_err(),
            "the garbage record must fail the handshake"
        );
        assert!(conn.is_failed(), "the failure is latched");

        conn.write_tls(&mut wire).expect("flush the fatal alert");
        let alert_len = wire.len();
        assert!(alert_len > 0, "the fatal alert must be emitted");

        assert!(
            conn.process_new_packets().is_err(),
            "a failed client keeps reporting the failure"
        );
        conn.write_tls(&mut wire)
            .expect("a second flush is harmless");
        assert_eq!(wire.len(), alert_len, "the fatal alert is emitted once");
    }
}
