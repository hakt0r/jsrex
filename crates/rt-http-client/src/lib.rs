//! The HTTPS `fetch` client (ADR-0001/0002): a TLS client request/response over
//! `rt_ring`.
//!
//! The request is serialized into a producer-owned buffer, encrypted by rustls,
//! laid down in a transmit arena and sent as `Op::Send { buf: BufRef }`. The
//! response is read from the receive arena, decrypted **directly into a plaintext
//! arena slot**, parsed in place with [`rt_net::parse_response`] and handed back
//! as a [`FetchedBody::Arena`](rt_net::FetchedBody::Arena) — a [`BufRef`] a JS
//! `Uint8Array` aliases, no copy.
//!
//! Only `https` URLs are accepted here; the plaintext `rt-net` client owns
//! `http`.
//!
//! # Copies and arena lifetime
//!
//! The request is serialized into a producer-owned `Vec` (like `rt-net`'s own
//! response body) and handed to rustls, which encrypts it into its record buffer;
//! the ciphertext is laid down in a transmit arena and sent from there, so the
//! kernel still reads arena bytes in place. The response **plaintext** is the
//! zero-copy leg: it is decrypted straight into a plaintext-arena slot and the
//! JS `Uint8Array` aliases it.
//!
//! Each call registers a small plaintext + transmit arena on the reactor, mirroring
//! `rt-net`'s per-request transmit arena. Both are freed when the call returns:
//! the transmit arena's sends are all complete, and the plaintext arena is held
//! (through a reactor ref on each returned body ref) until JS releases the view,
//! then dropped by the next reclaim pass. Sustained traffic no longer grows the
//! arena count.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::{FetchRequest, FetchedBody, FetchedResponse, Url};
use rt_ring::{FdRef, Op, Reactor};

use rt_http_common::arena::{self, SlotArena};
use rt_http_common::http2::ALPN_H2;
use rt_http_common::sys;
use rt_http_common::tls::{self, ClientConfig, TlsConn};

mod h2c;
mod retire;
mod session;
mod stream;
mod tls_client;
mod tls_io;
mod upload;
mod wire;
mod ws;

use session::SessionKey;
use tls_client::TlsClient;
use wire::{await_op, set_nodelay};

pub use h2c::{fetch_h2c, start_h2c_stream};
pub use stream::start_fetch_stream;
pub use upload::{cancel_upload, push_upload, register_upload};

pub use session::{close_idle, sweep_idle};

/// Default per-request budget covering connect, handshake, send and recv.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// A send that makes no progress for this long is failed rather than left to
/// pin the connection. The deadline restarts on every acknowledged byte, so a
/// slow uplink is never mistaken for a dead peer.
const SEND_DEADLINE: Duration = Duration::from_secs(10);

/// A request body this large goes over HTTP/1.1 even when it is buffered.
///
/// A peer that does not advertise `SETTINGS_INITIAL_WINDOW_SIZE` (the RFC
/// default is 64 KiB) throttles a single HTTP/2 stream to one window per RTT —
/// ~1.4 MB/s on a 45 ms uplink. HTTP/1.1 has no such stream window, so a large
/// body finishes in upload-bandwidth time instead of window/RTT time.
const H1_BODY_THRESHOLD: usize = 8 * 1024 * 1024;

fn needs_h1(request: &FetchRequest) -> bool {
    request.body_stream.is_some() || request.body.len() >= H1_BODY_THRESHOLD
}

/// The same trust roots and client auth, offering only `http/1.1` in ALPN.
fn http1_config(config: &ClientConfig) -> ClientConfig {
    let mut inner = (**config).clone();
    inner.alpn_protocols = vec![rt_http_common::http2::ALPN_HTTP11.to_vec()];
    Arc::new(inner)
}

/// Client plaintext arena slots (one response body may span a few records).
const CLIENT_PLAIN_COUNT: usize = 4;
/// Client ciphertext transmit slots.
const CLIENT_TX_COUNT: usize = 4;

pub use ws::{ws_connect, WsClient};

/// Fetch `url` with a `GET`, trusting the Mozilla root store.
pub async fn fetch(reactor: &Arc<Reactor>, url: &str) -> io::Result<FetchedResponse> {
    fetch_with(reactor, &FetchRequest::get(url)).await
}

/// Perform `request` (an `https` URL) with the default root store.
pub async fn fetch_with(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
) -> io::Result<FetchedResponse> {
    fetch_with_config(reactor, request, tls::client_config()).await
}

/// Perform `request` with an explicit client configuration (e.g. a custom CA).
pub async fn fetch_with_config(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
    config: ClientConfig,
) -> io::Result<FetchedResponse> {
    fetch_with_connect(reactor, request, config, None, None).await
}

/// Perform `request`, optionally overriding the connect target and/or the TLS
/// server name.
///
/// The URL supplies both by default. `connect_addr` overrides where the socket
/// dials; `server_name` overrides the **SNI name and certificate-match target**
/// (kept separate from the address: a caller can dial `127.0.0.1` while
/// presenting `a.example` in SNI).
pub async fn fetch_with_connect(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
    config: ClientConfig,
    connect_addr: Option<SocketAddr>,
    server_name: Option<&str>,
) -> io::Result<FetchedResponse> {
    let url = Url::parse(&request.url)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    if url.scheme != "https" {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("rt-http fetch: scheme {:?} is not https", url.scheme),
        ));
    }
    let addr = match connect_addr {
        Some(addr) => addr,
        None => url.socket_addr()?,
    };
    // SNI + certificate matching use the host, never the dialed IP.
    let key_name = server_name
        .map(str::to_string)
        .unwrap_or_else(|| url.host.clone());
    let server_name = rustls::pki_types::ServerName::try_from(key_name.clone()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-http: invalid TLS server name",
        )
    })?;
    fetch_inner(reactor, request, config, addr, server_name, &key_name).await
}

async fn fetch_inner(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
    config: ClientConfig,
    addr: SocketAddr,
    server_name: rustls::pki_types::ServerName<'static>,
    key_name: &str,
) -> io::Result<FetchedResponse> {
    let url = Url::parse(&request.url)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    let deadline = Instant::now() + request.timeout;
    let h1 = needs_h1(request);
    let config = if h1 { http1_config(&config) } else { config };

    let key = SessionKey::new("https", key_name, url.port, "h2");
    if !h1 {
        if let Some(reused) = session::take(reactor, &key) {
            match session::roundtrip(reused, request, &url, deadline).await {
                Ok(response) => return Ok(response),
                Err(e) if session::retryable(&e) => {}
                Err(e) => return Err(e),
            }
        }
    }

    arena::ensure_recv_arena(reactor)?;
    let plain = SlotArena::new(Arc::clone(reactor), arena::PLAIN_SLOT, CLIENT_PLAIN_COUNT)?;
    let tx = SlotArena::new(Arc::clone(reactor), arena::TX_SLOT, CLIENT_TX_COUNT)?;
    let rx_slot = plain.alloc().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "rt-http fetch: plaintext arena exhausted",
        )
    })?;

    let fd = sys::tcp_socket(addr)?;
    set_nodelay(fd);

    // connect(2) on the ring.
    let connect_op = reactor.submit(Op::Connect {
        fd: FdRef::raw(fd),
        addr: sys::tcp_sockaddr(addr),
    })?;
    match await_op(reactor, connect_op, deadline).await {
        Ok(c) if c.result == 0 => {}
        Ok(c) => {
            sys::close(fd);
            return Err(io::Error::from_raw_os_error(-c.result));
        }
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    }

    let tls = TlsConn::client(config, server_name)?;
    let recv_op = match reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    };
    let mut client = TlsClient::new(Arc::clone(reactor), fd, recv_op, tls, tx);

    if let Err(e) = client.handshake(deadline).await {
        client.close();
        return Err(e);
    }
    if client.tls.alpn_protocol().as_deref() == Some(ALPN_H2) {
        let h2 = session::tls_session(reactor, &url, key_name, client);
        return session::roundtrip(h2, request, &url, deadline).await;
    }

    let outcome = client
        .run_h1(request, &url, &plain, rx_slot, deadline)
        .await;
    client.close();
    // Hold the plaintext arena for any zero-copy body ref the response returns;
    // `plain` and `client.tx` are dropped here, freeing their arenas once idle.
    hold_plaintext(reactor, &outcome);
    outcome
}

/// Take a reactor ref on every plaintext-arena body ref the response hands back,
/// so the per-request arena is freed only after JS has released the view.
fn hold_plaintext(reactor: &Reactor, outcome: &io::Result<FetchedResponse>) {
    let Ok(response) = outcome else {
        return;
    };
    if let FetchedBody::Arena(refs) = &response.body {
        for r in refs {
            reactor.acquire(*r);
        }
    }
}

/// Open a TLS connection to `addr`, send `server_name` in SNI, complete the
/// handshake and return the peer's certificate chain (DER).
///
/// Used to observe which certificate a server selected by SNI. The connection is
/// closed without sending a request.
pub async fn probe_peer_certificates(
    reactor: &Arc<Reactor>,
    addr: SocketAddr,
    config: ClientConfig,
    server_name: rustls::pki_types::ServerName<'static>,
) -> io::Result<Vec<Vec<u8>>> {
    let deadline = Instant::now() + DEFAULT_TIMEOUT;
    arena::ensure_recv_arena(reactor)?;
    let tx = SlotArena::new(Arc::clone(reactor), arena::TX_SLOT, CLIENT_TX_COUNT)?;

    let fd = sys::tcp_socket(addr)?;
    set_nodelay(fd);
    let connect_op = reactor.submit(Op::Connect {
        fd: FdRef::raw(fd),
        addr: sys::tcp_sockaddr(addr),
    })?;
    match await_op(reactor, connect_op, deadline).await {
        Ok(c) if c.result == 0 => {}
        Ok(c) => {
            sys::close(fd);
            return Err(io::Error::from_raw_os_error(-c.result));
        }
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    }

    let tls = TlsConn::client(config, server_name)?;
    let recv_op = match reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    };
    let mut client = TlsClient::new(Arc::clone(reactor), fd, recv_op, tls, tx);
    let result = client.handshake(deadline).await;
    let certs = client.tls.peer_certificates();
    client.close();
    result?;
    certs.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "rt-http: server presented no certificate",
        )
    })
}
