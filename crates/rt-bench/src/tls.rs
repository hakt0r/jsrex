//! Client-side TLS for the load generator.
//!
//! Two modes, same handshake:
//!
//! * default — rustls keeps the record layer and the caller drives it. Correct
//!   against every TLS stack; a small response costs ~1–2 µs of client CPU,
//!   which is far below what the generator can spend.
//! * `LG_KTLS=1` — hand the extracted keys to the kernel and continue as a
//!   plaintext byte pipe. Cheapest, but the kernel needs a record boundary at
//!   the handoff, and a server that emits a post-handshake ticket *after* the
//!   handoff desynchronises it (Bun does).
//!
//! Reads are record-aligned in both modes: `Stream` returns exactly one whole
//! TLS record per `read`, so rustls never buffers a half record.

use std::io::{self, Read, Write};
use std::os::fd::RawFd;
use std::sync::{Arc, OnceLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};

/// How long one poll waits for a post-handshake ticket before taking the keys
/// (`poll(2)` takes milliseconds).
const TICKET_SLICE_MS: i32 = 2;
const TICKET_POLLS: usize = 4;
const RECORD_HEADER: usize = 5;

pub fn config() -> io::Result<Arc<ClientConfig>> {
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider().clone()))
        .with_safe_default_protocol_versions()
        .map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoVerify))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.resumption = rustls::client::Resumption::disabled();
    config.enable_secret_extraction = true;
    Ok(Arc::new(config))
}

fn provider() -> &'static CryptoProvider {
    static PROVIDER: OnceLock<CryptoProvider> = OnceLock::new();
    PROVIDER.get_or_init(rustls::crypto::aws_lc_rs::default_provider)
}

/// Run the handshake on `fd` and return a live connection. Nothing is installed
/// on the socket; the caller decides between rustls and kTLS from here.
pub fn connect(
    fd: RawFd,
    config: Arc<ClientConfig>,
    server_name: &str,
) -> io::Result<ClientConnection> {
    let name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "rt-bench: bad server name"))?;
    let mut conn = ClientConnection::new(config, name).map_err(io::Error::other)?;
    let mut stream = Stream(fd);
    while conn.is_handshaking() {
        while conn.wants_write() {
            conn.write_tls(&mut stream)?;
        }
        if !conn.is_handshaking() {
            break;
        }
        conn.read_tls(&mut stream)?;
        conn.process_new_packets().map_err(io::Error::other)?;
    }
    while conn.wants_write() {
        conn.write_tls(&mut stream)?;
    }
    Ok(conn)
}

/// Move the connection onto the kernel record layer. Call only after
/// [`connect`] and [`drain_tickets`], so no record is half-consumed.
pub fn install_ktls(fd: RawFd, conn: ClientConnection) -> io::Result<()> {
    let version = conn
        .protocol_version()
        .ok_or_else(|| io::Error::other("rt-bench: tls handshake left no version"))?;
    let secrets = conn.dangerous_extract_secrets().map_err(io::Error::other)?;
    rt_http::tls::ktls::install(fd, secrets, version)
}

/// Absorb whatever the server sends after the handshake (session tickets) so
/// the kernel starts at a clean boundary.
pub fn drain_tickets(conn: &mut ClientConnection, fd: RawFd) -> io::Result<()> {
    for _ in 0..TICKET_POLLS {
        if !readable(fd, TICKET_SLICE_MS)? {
            break;
        }
        match conn.read_tls(&mut Stream(fd)) {
            Ok(0) => break,
            Ok(_) => {
                conn.process_new_packets().map_err(io::Error::other)?;
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn readable(fd: RawFd, timeout_ms: i32) -> io::Result<bool> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: `pfd` is a live pollfd for the duration of the call.
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if rc >= 0 {
            return Ok(rc > 0 && pfd.revents != 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// A socket that blocks the calling thread, so the handshake needs no runtime.
/// Reads return exactly one complete TLS record; a half-consumed record would
/// leave rustls and the kernel disagreeing about where records begin.
struct Stream(RawFd);

impl Read for Stream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut header = [0u8; RECORD_HEADER];
        if !peek_exact(self.0, &mut header)? {
            return Ok(0);
        }
        let body = usize::from(u16::from_be_bytes([header[3], header[4]]));
        let want = (RECORD_HEADER + body).min(out.len());
        read_exact(self.0, &mut out[..want])
    }
}

fn peek_exact(fd: RawFd, buf: &mut [u8]) -> io::Result<bool> {
    loop {
        // SAFETY: `buf` is a live writable slice and `fd` is an open socket.
        let rc = unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_PEEK) };
        if rc > 0 {
            if rc as usize >= buf.len() {
                return Ok(true);
            }
            wait(fd, libc::POLLIN)?;
            continue;
        }
        if rc == 0 {
            return Ok(false);
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::WouldBlock => wait(fd, libc::POLLIN)?,
            io::ErrorKind::Interrupted => {}
            _ => return Err(error),
        }
    }
}

fn read_exact(fd: RawFd, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        // SAFETY: `buf[filled..]` is a live writable slice and `fd` is an open socket.
        let rc = unsafe { libc::read(fd, buf[filled..].as_mut_ptr().cast(), buf.len() - filled) };
        if rc > 0 {
            filled += rc as usize;
            continue;
        }
        if rc == 0 {
            break;
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::WouldBlock => wait(fd, libc::POLLIN)?,
            io::ErrorKind::Interrupted => {}
            _ => return Err(error),
        }
    }
    Ok(filled)
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        loop {
            // SAFETY: `buf` is a live readable slice and `fd` is an open socket.
            let rc = unsafe { libc::write(self.0, buf.as_ptr().cast(), buf.len()) };
            if rc >= 0 {
                return Ok(rc as usize);
            }
            match io::Error::last_os_error().kind() {
                io::ErrorKind::WouldBlock => wait(self.0, libc::POLLOUT)?,
                io::ErrorKind::Interrupted => {}
                _ => return Err(io::Error::last_os_error()),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn wait(fd: RawFd, events: i16) -> io::Result<()> {
    let mut pfd = libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    loop {
        // SAFETY: `pfd` is a live pollfd for the duration of the call.
        let rc = unsafe { libc::poll(&mut pfd, 1, -1) };
        if rc > 0 {
            return Ok(());
        }
        if rc == 0 {
            continue;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// The generator is its own CA: it benchmarks loopback endpoints whose
/// certificates it does not care about.
#[derive(Debug)]
struct NoVerify;

impl ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}
