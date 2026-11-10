//! The `wss://` WebSocket client: the RFC 6455 handshake and frame I/O over the
//! `rt-http` TLS transport.
//!
//! `rt-net` owns the plaintext `ws://` client and the RFC 6455 codec
//! ([`rt_net::Assembler`], [`rt_net::encode_frame`], the handshake helpers). This
//! module reuses all of that framing — it only swaps the transport: bytes are
//! encrypted and decrypted by `rustls` on the ring and driven exactly like
//! `fetch`'s TLS client. Client frames are masked, as RFC 6455 requires.
//!
//! The peer name for SNI and certificate matching comes from the URL host, never
//! the dialed address; `ws_connect(…, server_name)` may override it independently.

use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::{
    accept_key, client_key, close_payload, encode_frame, encode_frame_rsv1, permessage_deflate,
    Assembler, CancelToken, Headers, Incoming, Url, WsClientConfig, WsMessage, OP_BINARY, OP_CLOSE,
    OP_PING, OP_PONG, OP_TEXT,
};
use rt_ring::{FdRef, Op, Reactor};

use rt_http_common::arena::{self, SlotArena};
use rt_http_common::sys;
use rt_http_common::tls::{ClientConfig, TlsConn};

use super::tls_client::TlsClient;
use super::wire::await_op;
use super::{CLIENT_PLAIN_COUNT, CLIENT_TX_COUNT};

/// A connected `wss://` WebSocket client.
pub struct WsClient {
    inner: TlsClient,
    plain: SlotArena,
    rx_slot: u32,
    asm: Assembler,
    read: Vec<u8>,
    pending: VecDeque<Incoming>,
    scratch: Vec<Incoming>,
    timeout: Duration,
    deflate: bool,
    closed: bool,
    cancel: Arc<CancelToken>,
}

/// Connect to a `wss://` URL and complete the opening handshake over TLS.
///
/// `connect_addr` overrides where the socket dials; `server_name` overrides the
/// SNI / certificate-match name (both default to the URL's host).
pub async fn ws_connect(
    reactor: &Arc<Reactor>,
    config: ClientConfig,
    url: &str,
    connect_addr: Option<SocketAddr>,
    server_name: Option<&str>,
) -> io::Result<WsClient> {
    let parsed = wss_url(url)?;
    let addr = match connect_addr {
        Some(addr) => addr,
        None => parsed.socket_addr()?,
    };
    let name = server_name
        .map(str::to_string)
        .unwrap_or_else(|| parsed.host.clone());
    let server_name = rustls::pki_types::ServerName::try_from(name).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-http websocket: invalid server name",
        )
    })?;
    connect_at(reactor, config, &parsed, addr, server_name).await
}

async fn connect_at(
    reactor: &Arc<Reactor>,
    config: ClientConfig,
    url: &Url,
    addr: SocketAddr,
    server_name: rustls::pki_types::ServerName<'static>,
) -> io::Result<WsClient> {
    let cfg = WsClientConfig::default();
    let deadline = Instant::now() + cfg.timeout;
    arena::ensure_recv_arena(reactor)?;
    let plain = SlotArena::new(Arc::clone(reactor), arena::PLAIN_SLOT, CLIENT_PLAIN_COUNT)?;
    let tx = SlotArena::new(Arc::clone(reactor), arena::TX_SLOT, CLIENT_TX_COUNT)?;
    let rx_slot = plain.alloc().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "rt-http websocket: plaintext arena exhausted",
        )
    })?;

    let fd = sys::tcp_socket(addr)?;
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
    let inner = TlsClient::new(Arc::clone(reactor), fd, recv_op, tls, tx);
    let cancel = CancelToken::new();
    cancel.track(Some(recv_op));
    let mut client = WsClient {
        inner,
        plain,
        rx_slot,
        asm: Assembler::for_client(cfg.max_message),
        read: Vec::new(),
        pending: VecDeque::new(),
        scratch: Vec::new(),
        timeout: cfg.timeout,
        deflate: false,
        closed: false,
        cancel,
    };
    let deflate = client.handshake(url).await?;
    client.deflate = deflate;
    client.asm.enable_deflate(deflate);
    client.pump()?;
    Ok(client)
}

impl WsClient {
    /// Whether the connection has been closed by either side.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The shared cancellation handle for this connection's pending read.
    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.cancel)
    }

    /// Send a complete application message, masked.
    pub async fn send(&mut self, msg: &WsMessage) -> io::Result<()> {
        self.send_frame(msg.opcode(), msg.as_bytes()).await
    }

    /// Send a masked text message.
    pub async fn send_text(&mut self, text: &str) -> io::Result<()> {
        self.send_frame(OP_TEXT, text.as_bytes()).await
    }

    /// Send a masked binary message.
    pub async fn send_binary(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.send_frame(OP_BINARY, bytes).await
    }

    /// Send a ping control frame.
    pub async fn send_ping(&mut self, payload: &[u8]) -> io::Result<()> {
        self.send_frame(OP_PING, payload).await
    }

    /// Send a close control frame (does not wait for the peer's echo).
    pub async fn close(&mut self, code: Option<u16>, reason: &str) -> io::Result<()> {
        let payload = close_payload(code, reason);
        self.closed = true;
        self.send_frame(OP_CLOSE, &payload).await
    }

    /// Await the next inbound event, auto-answering pings.
    pub async fn recv(&mut self) -> io::Result<Incoming> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                if let Incoming::Ping(payload) = &event {
                    let payload = payload.clone();
                    self.send_frame(OP_PONG, &payload).await?;
                }
                if matches!(&event, Incoming::Close { .. }) {
                    self.closed = true;
                }
                return Ok(event);
            }
            if self.closed || self.cancel.is_cancelled() {
                self.closed = true;
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "websocket is closed",
                ));
            }
            self.fill().await?;
        }
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let mask = Some(fresh_mask_key()?);
        let frame = if opcode & 0x08 != 0 || !self.deflate {
            encode_frame(opcode, true, payload, mask)
        } else {
            let compressed = permessage_deflate::compress(payload).map_err(to_io)?;
            encode_frame_rsv1(opcode, true, &compressed, mask, true)
        };
        let deadline = Instant::now() + self.timeout;
        self.inner.write_all(&frame, deadline).await
    }

    async fn handshake(&mut self, url: &Url) -> io::Result<bool> {
        let deadline = Instant::now() + self.timeout;
        self.inner.handshake(deadline).await?;
        let key = client_key();
        let request = handshake_request(url, &key);
        self.inner.write_all(request.as_bytes(), deadline).await?;
        let (status, headers) = self.read_reply(deadline).await?;
        validate_accept(status, &headers, &key)?;
        validate_extensions(&headers)
    }

    async fn read_reply(&mut self, deadline: Instant) -> io::Result<(u16, Headers)> {
        loop {
            if let Some(end) = find_headers_end(&self.read) {
                let head = end + 4;
                let (status, headers) = parse_reply(&self.read[..head])?;
                self.read.drain(..head);
                return Ok((status, headers));
            }
            let n = {
                let slot = self.plain.slot_mut(self.rx_slot);
                self.inner.read_some(slot, deadline).await?
            };
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "websocket handshake: peer closed before replying",
                ));
            }
            self.read
                .extend_from_slice(&self.plain.slot_mut(self.rx_slot)[..n]);
        }
    }

    async fn fill(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + self.timeout;
        let n = {
            let slot = self.plain.slot_mut(self.rx_slot);
            self.inner.read_some(slot, deadline).await?
        };
        if n == 0 {
            self.closed = true;
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "websocket peer closed the connection",
            ));
        }
        self.read
            .extend_from_slice(&self.plain.slot_mut(self.rx_slot)[..n]);
        self.pump()
    }

    fn pump(&mut self) -> io::Result<()> {
        let mut events = std::mem::take(&mut self.scratch);
        events.clear();
        let consumed = self.asm.feed(&self.read, &mut events).map_err(to_io)?;
        self.read.drain(..consumed);
        for event in events.drain(..) {
            self.pending.push_back(event);
        }
        self.scratch = events;
        Ok(())
    }
}

impl Drop for WsClient {
    fn drop(&mut self) {
        self.inner.close();
    }
}

fn wss_url(url: &str) -> io::Result<Url> {
    let normalized = match url.split_once("://") {
        Some(("wss", rest)) => format!("https://{rest}"),
        Some(("ws", _)) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt-http websocket: plaintext `ws://` is served by rt-net",
            ))
        }
        _ => url.to_string(),
    };
    let parsed = Url::parse(&normalized)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    if parsed.scheme != "https" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-http websocket: only `wss://` is accepted here",
        ));
    }
    Ok(parsed)
}

fn handshake_request(url: &Url, key: &str) -> String {
    format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Extensions: {}\r\n\r\n",
        url.request_target(),
        url.host_header(),
        key,
        permessage_deflate::CLIENT_OFFER,
    )
}

fn parse_reply(head: &[u8]) -> io::Result<(u16, Headers)> {
    let Some((view, _used)) = rt_net::parse_response(head, true)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "websocket handshake: incomplete reply",
        ));
    };
    let mut headers = Headers::with_capacity(view.headers.len());
    for (name, value) in view.headers.iter() {
        headers.append(name.to_string(), value.to_vec());
    }
    Ok((view.status, headers))
}

fn validate_accept(status: u16, headers: &Headers, key: &str) -> io::Result<()> {
    if status != 101 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("websocket handshake: server replied {status}"),
        ));
    }
    let got = headers.get_str("sec-websocket-accept").unwrap_or("");
    if got != accept_key(key) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "websocket handshake: Sec-WebSocket-Accept did not match",
        ));
    }
    Ok(())
}

fn validate_extensions(headers: &Headers) -> io::Result<bool> {
    let header = headers.get_str("sec-websocket-extensions");
    permessage_deflate::client_validate(header)
        .map(|deflate| deflate.is_some())
        .map_err(to_io)
}

fn fresh_mask_key() -> io::Result<[u8; 4]> {
    let mut key = [0u8; 4];
    let mut filled = 0;
    while filled < key.len() {
        // SAFETY: `key[filled..]` is a live slice; `getrandom` writes at most its
        // length and returns the count or a negative errno.
        let n =
            unsafe { libc::getrandom(key[filled..].as_mut_ptr().cast(), key.len() - filled, 0) };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        filled += n as usize;
    }
    Ok(key)
}

fn find_headers_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn to_io(err: rt_net::WsError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err.to_string())
}
