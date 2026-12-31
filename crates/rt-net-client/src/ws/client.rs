//! The WebSocket client: an RFC 6455 handshake and frame I/O over the ring.
//!
//! The handshake request is written into a transmit-arena slot and submitted as
//! `Op::Send`; the server's `101` is read into the receive arena and validated
//! against `Sec-WebSocket-Accept`. After the upgrade every client frame is
//! masked (RFC 6455); inbound frames are unmasked by the shared
//! [`Assembler`](super::assembler::Assembler).
//!
//! Only `ws://` (plaintext) is wired here. `wss://` needs the `rustls` client in
//! `rt-http` (Track K) and is rejected with a clear message rather than sent in
//! the clear.

use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{FdRef, Op, Reactor};

use crate::cancel::CancelToken;
use crate::dns;
use crate::fetch::transfer::connect_any;
use crate::fetch::{await_op_refs, cancel_and_reap, cancel_and_reap_bytes};
use rt_net_common::arena::{self, TxArena};
use rt_net_common::http::{parse_response, Headers};
use rt_net_common::sys;
use rt_net_common::url::Url;

use super::client_io::*;
use super::to_io;
use super::write::{WsSender, WsShared};
use rt_net_common::ws::assembler::{Assembler, Incoming, WsMessage};
use rt_net_common::ws::frame::DEFAULT_MAX_MESSAGE;
use rt_net_common::ws::handshake::{self, accept_key, extension_header};
use rt_net_common::ws::permessage_deflate;

/// Shrink the read buffer back to `READ_KEEP` once it is empty enough and its
/// capacity has grown past this.
const READ_SHRINK: usize = 64 * 1024;
const READ_KEEP: usize = 8 * 1024;

/// Client handshake and frame limits.
#[derive(Debug, Clone)]
pub struct WsClientConfig {
    pub max_message: usize,
    pub timeout: Duration,
}

impl Default for WsClientConfig {
    fn default() -> Self {
        Self {
            max_message: DEFAULT_MAX_MESSAGE,
            timeout: Duration::from_secs(30),
        }
    }
}

/// A connected WebSocket client.
pub struct WsClient {
    shared: Arc<WsShared>,
    asm: Assembler,
    read: Vec<u8>,
    pending: VecDeque<Incoming>,
    scratch: Vec<Incoming>,
    /// The receive currently armed on the ring, if any.
    armed: Option<rt_ring::OpId>,
}

impl WsClient {
    /// Connect to a `ws://` URL and complete the opening handshake.
    pub async fn connect(reactor: &Arc<Reactor>, url: &str) -> io::Result<WsClient> {
        Self::connect_with(reactor, url, WsClientConfig::default()).await
    }

    /// Connect with explicit limits.
    pub async fn connect_with(
        reactor: &Arc<Reactor>,
        url: &str,
        config: WsClientConfig,
    ) -> io::Result<WsClient> {
        let url = ws_url(url)?;
        let addrs = dns::resolve(&url.host, url.port).await?;
        arena::ensure_recv_arena(reactor)?;
        let deadline = Instant::now() + config.timeout;
        let fd = connect_any(reactor, &addrs, deadline).await?;
        let mut tx = TxArena::new(Arc::clone(reactor), arena::TX_SLOT, 2)?;

        let key = handshake::client_key();
        let request = handshake_request(&url, &key);
        if let Err(e) = send_all(reactor, &mut tx, fd, request.as_bytes(), deadline).await {
            sys::close(fd);
            return Err(e);
        }
        let (reply, leftover) = match read_handshake(reactor, fd, deadline).await {
            Ok(pair) => pair,
            Err(e) => {
                sys::close(fd);
                return Err(e);
            }
        };
        if let Err(e) = validate_accept(&reply, &key) {
            sys::close(fd);
            return Err(e);
        }
        let deflate = match validate_extensions(&reply) {
            Ok(deflate) => deflate,
            Err(e) => {
                sys::close(fd);
                return Err(e);
            }
        };
        let shared = Arc::new(WsShared::new(
            Arc::clone(reactor),
            fd,
            tx,
            config.timeout,
            deflate,
        ));
        let mut asm = Assembler::for_client(config.max_message);
        asm.enable_deflate(deflate);

        let mut client = WsClient {
            shared,
            asm,
            read: leftover,
            pending: VecDeque::new(),
            scratch: Vec::new(),
            armed: None,
        };
        client.pump()?;
        Ok(client)
    }

    /// The fd of the underlying socket.
    pub fn fd(&self) -> i32 {
        self.shared.fd
    }

    /// Whether the connection has been closed by either side.
    pub fn is_closed(&self) -> bool {
        self.shared.is_closed()
    }

    /// The shared cancellation handle for this connection's pending reads.
    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.shared.cancel)
    }

    /// A handle that can send frames while this client awaits `recv()`.
    pub fn sender(&self) -> WsSender {
        WsSender::new(Arc::clone(&self.shared))
    }

    /// Send a complete application message, masked and compressed if negotiated.
    pub async fn send(&mut self, msg: &WsMessage) -> io::Result<()> {
        self.sender().send(msg).await
    }

    /// Send a masked text message.
    pub async fn send_text(&mut self, text: &str) -> io::Result<()> {
        self.sender().send_text(text).await
    }

    /// Send a masked binary message.
    pub async fn send_binary(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sender().send_binary(bytes).await
    }

    /// Send a ping control frame.
    pub async fn send_ping(&mut self, payload: &[u8]) -> io::Result<()> {
        self.sender().send_ping(payload).await
    }

    /// Send a close control frame (does not wait for the peer's echo).
    pub async fn close(&mut self, code: Option<u16>, reason: &str) -> io::Result<()> {
        self.sender().close(code, reason).await
    }

    /// Await the next inbound event, auto-answering pings.
    pub async fn recv(&mut self) -> io::Result<Incoming> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                if let Incoming::Ping(payload) = &event {
                    self.sender().send_pong(payload).await?;
                }
                if matches!(&event, Incoming::Close { .. }) {
                    self.shared.mark_closed();
                }
                return Ok(event);
            }
            if self.shared.is_closed() || self.shared.cancel.is_cancelled() {
                self.shared.mark_closed();
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "websocket is closed",
                ));
            }
            self.fill().await?;
        }
    }

    /// Cancel any armed receive and wait for it to settle. Call before the
    /// descriptor is closed so no op is left naming a closed fd.
    pub async fn shutdown(&mut self) {
        self.shared.mark_closed();
        if let Some(op) = self.armed.take() {
            cancel_and_reap(&self.shared.reactor, op).await;
        }
    }

    async fn fill(&mut self) -> io::Result<()> {
        if self.shared.is_closed() || self.shared.cancel.is_cancelled() {
            self.shared.mark_closed();
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "websocket is closed",
            ));
        }
        let deadline = Instant::now() + self.shared.timeout;
        let op = self.shared.reactor.submit_watched(Op::Recv {
            fd: FdRef::raw(self.shared.fd),
        })?;
        self.armed = Some(op);
        self.shared.cancel.track(Some(op));
        let completion = await_op_refs(&self.shared.reactor, op, deadline).await;
        self.armed = None;
        self.shared.cancel.track(None);
        let (completion, refs) = match completion {
            Ok(pair) => pair,
            Err(error) => {
                cancel_and_reap(&self.shared.reactor, op).await;
                return Err(error);
            }
        };
        for r in refs {
            let arena = self.shared.reactor.arena(r.arena);
            self.read
                .extend_from_slice(&arena[r.offset as usize..(r.offset + r.len) as usize]);
            self.shared.reactor.release(r);
        }
        // `Recv` is multishot: cancel it and reap the terminal CQE before
        // returning, so no op is left armed after the read it produced. Anything
        // the receive took off the socket in the cancel window belongs to the
        // stream, so it is appended rather than dropped.
        self.read
            .extend_from_slice(&cancel_and_reap_bytes(&self.shared.reactor, op).await);
        if completion.result <= 0 {
            self.shared.mark_closed();
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "websocket peer closed the connection",
            ));
        }
        self.pump()
    }

    fn pump(&mut self) -> io::Result<()> {
        let mut events = std::mem::take(&mut self.scratch);
        events.clear();
        let consumed = self.asm.feed(&self.read, &mut events).map_err(to_io)?;
        self.read.drain(..consumed);
        self.shrink_read();
        for event in events.drain(..) {
            self.pending.push_back(event);
        }
        self.scratch = events;
        Ok(())
    }

    fn shrink_read(&mut self) {
        if self.read.capacity() > READ_SHRINK && self.read.len() < READ_KEEP {
            self.read.shrink_to(READ_KEEP);
        }
    }
}

impl Drop for WsClient {
    fn drop(&mut self) {
        if let Some(op) = self.armed.take() {
            self.shared.reactor.unwatch_op(op);
            let _ = self.shared.reactor.submit(Op::Cancel { target: op });
        }
    }
}

fn ws_url(url: &str) -> io::Result<Url> {
    let normalized = match url.split_once("://") {
        Some(("ws", rest)) => format!("http://{rest}"),
        Some(("wss", _)) => return Err(tls_error()),
        _ => url.to_string(),
    };
    let parsed = Url::parse(&normalized)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    if parsed.scheme == "https" {
        return Err(tls_error());
    }
    Ok(parsed)
}

fn tls_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "rt-net: `wss://` needs the rustls client in rt-http (Track K); not wired here",
    )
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

fn validate_accept(reply: &HandshakeReply, key: &str) -> io::Result<()> {
    if reply.status != 101 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("websocket handshake: server replied {}", reply.status),
        ));
    }
    let got = reply.headers.get_str("sec-websocket-accept").unwrap_or("");
    if got != accept_key(key) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "websocket handshake: Sec-WebSocket-Accept did not match",
        ));
    }
    Ok(())
}

fn validate_extensions(reply: &HandshakeReply) -> io::Result<bool> {
    let header = extension_header(reply.headers.get_all("sec-websocket-extensions"));
    let negotiated = permessage_deflate::client_validate(header.as_deref()).map_err(to_io)?;
    Ok(negotiated.is_some())
}

pub(crate) struct HandshakeReply {
    status: u16,
    headers: Headers,
}

mod read_handshake;
pub(crate) use read_handshake::*;
