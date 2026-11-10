//! kTLS: install rustls's negotiated traffic keys on the socket, after which the
//! kernel encrypts `send`/`recv` and the ring's plaintext path serves TLS too.
//!
//! Only AEAD suites the kernel implements are eligible. A host without the
//! `tls` ULP reports unavailable at startup, so connections stay on rustls;
//! a per-connection install failure closes that connection rather than
//! continuing with an ambiguous record layer.

use std::io;
use std::mem::size_of;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::fd::{AsRawFd, RawFd};
use std::sync::OnceLock;

use rustls::crypto::cipher::Iv;
use rustls::{
    CipherSuite, ConnectionTrafficSecrets, ExtractedSecrets, ProtocolVersion, SupportedCipherSuite,
};

const SOL_TLS: libc::c_int = 282;
const TLS_TX: libc::c_int = 1;
const TLS_RX: libc::c_int = 2;
const TLS_1_2_VERSION: u16 = 0x0303;
const TLS_1_3_VERSION: u16 = 0x0304;

const CIPHER_AES_GCM_128: u16 = 51;
const CIPHER_AES_GCM_256: u16 = 52;
const CIPHER_CHACHA20_POLY1305: u16 = 54;

#[repr(C)]
#[derive(Clone, Copy)]
struct CryptoInfo {
    version: u16,
    cipher_type: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AesGcm128 {
    info: CryptoInfo,
    iv: [u8; 8],
    key: [u8; 16],
    salt: [u8; 4],
    rec_seq: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AesGcm256 {
    info: CryptoInfo,
    iv: [u8; 8],
    key: [u8; 32],
    salt: [u8; 4],
    rec_seq: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Chacha20Poly1305 {
    info: CryptoInfo,
    iv: [u8; 12],
    key: [u8; 32],
    rec_seq: [u8; 8],
}

/// Whether the running kernel exposes the TLS ULP. Probed once per process: a
/// missing `tls` module is a host property, not a per-connection one.
pub fn available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| probe().unwrap_or(false))
}

fn probe() -> io::Result<bool> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let client = TcpStream::connect(listener.local_addr()?)?;
    let (server, _) = listener.accept()?;
    let available = enable_ulp(server.as_raw_fd()).is_ok();
    drop(client);
    Ok(available)
}

/// Whether the kernel implements this suite's AEAD. Checked before the rustls
/// connection is consumed, so an unsupported suite stays on rustls.
pub fn supports(suite: SupportedCipherSuite) -> bool {
    matches!(
        suite.suite(),
        CipherSuite::TLS13_AES_128_GCM_SHA256
            | CipherSuite::TLS13_AES_256_GCM_SHA384
            | CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256
            | CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384
            | CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256
            | CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384
            | CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256
    )
}

/// Move both directions onto the kernel record layer, starting at the sequence
/// numbers rustls has already reached.
pub fn install(fd: RawFd, secrets: ExtractedSecrets, version: ProtocolVersion) -> io::Result<()> {
    enable_ulp(fd)?;
    let (tx_seq, tx) = secrets.tx;
    let (rx_seq, rx) = secrets.rx;
    install_tx(fd, tx_seq, tx, version)?;
    install_rx(fd, rx_seq, rx, version)
}

/// Reinstall the transmit key after a TLS 1.3 key update (`seq` starts at 0).
#[allow(dead_code)]
pub fn install_tx(
    fd: RawFd,
    seq: u64,
    secret: ConnectionTrafficSecrets,
    version: ProtocolVersion,
) -> io::Result<()> {
    set_secret(fd, TLS_TX, seq, secret, kernel_version(version)?)
}

/// Reinstall the receive key after a peer TLS 1.3 key update (`seq` starts at 0).
#[allow(dead_code)]
pub fn install_rx(
    fd: RawFd,
    seq: u64,
    secret: ConnectionTrafficSecrets,
    version: ProtocolVersion,
) -> io::Result<()> {
    set_secret(fd, TLS_RX, seq, secret, kernel_version(version)?)
}

fn kernel_version(version: ProtocolVersion) -> io::Result<u16> {
    match version {
        ProtocolVersion::TLSv1_2 => Ok(TLS_1_2_VERSION),
        ProtocolVersion::TLSv1_3 => Ok(TLS_1_3_VERSION),
        _ => Err(unsupported("protocol version")),
    }
}

fn enable_ulp(fd: RawFd) -> io::Result<()> {
    let name = b"tls\0";
    // SAFETY: `name` is a live, NUL-terminated string for the duration of the call.
    let rc = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_TCP,
            libc::TCP_ULP,
            name.as_ptr().cast(),
            name.len() as libc::socklen_t,
        )
    };
    result(rc)
}

fn set_secret(
    fd: RawFd,
    option: libc::c_int,
    seq: u64,
    secret: ConnectionTrafficSecrets,
    version: u16,
) -> io::Result<()> {
    match secret {
        ConnectionTrafficSecrets::Aes128Gcm { key, iv } => {
            let mut info = AesGcm128 {
                info: CryptoInfo {
                    version,
                    cipher_type: CIPHER_AES_GCM_128,
                },
                iv: [0; 8],
                key: [0; 16],
                salt: [0; 4],
                rec_seq: seq.to_be_bytes(),
            };
            split_nonce(&iv, &mut info.salt, &mut info.iv)?;
            info.key.copy_from_slice(key.as_ref());
            setsockopt(fd, option, &info)
        }
        ConnectionTrafficSecrets::Aes256Gcm { key, iv } => {
            let mut info = AesGcm256 {
                info: CryptoInfo {
                    version,
                    cipher_type: CIPHER_AES_GCM_256,
                },
                iv: [0; 8],
                key: [0; 32],
                salt: [0; 4],
                rec_seq: seq.to_be_bytes(),
            };
            split_nonce(&iv, &mut info.salt, &mut info.iv)?;
            info.key.copy_from_slice(key.as_ref());
            setsockopt(fd, option, &info)
        }
        ConnectionTrafficSecrets::Chacha20Poly1305 { key, iv } => {
            let mut info = Chacha20Poly1305 {
                info: CryptoInfo {
                    version,
                    cipher_type: CIPHER_CHACHA20_POLY1305,
                },
                iv: [0; 12],
                key: [0; 32],
                rec_seq: seq.to_be_bytes(),
            };
            info.iv.copy_from_slice(iv.as_ref());
            info.key.copy_from_slice(key.as_ref());
            setsockopt(fd, option, &info)
        }
        _ => Err(unsupported("cipher suite")),
    }
}

/// rustls reports the 12-byte nonce; the kernel splits it into the 4-byte salt
/// and the 8-byte initial counter for AES-GCM.
const SALT_LEN: usize = 4;

fn split_nonce(iv: &Iv, salt: &mut [u8; SALT_LEN], explicit: &mut [u8; 8]) -> io::Result<()> {
    let bytes = iv.as_ref();
    if bytes.len() != SALT_LEN + explicit.len() {
        return Err(unsupported("nonce length"));
    }
    salt.copy_from_slice(&bytes[..SALT_LEN]);
    explicit.copy_from_slice(&bytes[SALT_LEN..]);
    Ok(())
}

fn setsockopt<T>(fd: RawFd, option: libc::c_int, value: &T) -> io::Result<()> {
    // SAFETY: `value` points at a live `repr(C)` kernel ABI struct of `size_of::<T>()`.
    let rc = unsafe {
        libc::setsockopt(
            fd,
            SOL_TLS,
            option,
            (value as *const T).cast(),
            size_of::<T>() as libc::socklen_t,
        )
    };
    result(rc)
}

fn result(rc: libc::c_int) -> io::Result<()> {
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("rt-http: kernel TLS does not support this {what}"),
    )
}
