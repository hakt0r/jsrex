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
use rt_net_common::ws::assembler::{close_payload, Assembler, Incoming, WsMessage};
use rt_net_common::ws::frame::{
    encode_frame, encode_frame_rsv1, WsError, DEFAULT_MAX_MESSAGE, OP_BINARY, OP_CLOSE, OP_PING,
    OP_PONG, OP_TEXT,
};
use rt_net_common::ws::handshake::{self, accept_key, extension_header};
use rt_net_common::ws::{mask, permessage_deflate};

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
    reactor: Arc<Reactor>,
    fd: i32,
    tx: TxArena,
    asm: Assembler,
    read: Vec<u8>,
    pending: VecDeque<Incoming>,
    scratch: Vec<Incoming>,
    timeout: Duration,
    deflate: bool,
    closed: bool,
    cancel: Arc<CancelToken>,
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
        let mut asm = Assembler::for_client(config.max_message);
        asm.enable_deflate(deflate);

        let mut client = WsClient {
            reactor: Arc::clone(reactor),
            fd,
            tx,
            asm,
            read: leftover,
            pending: VecDeque::new(),
            scratch: Vec::new(),
            timeout: config.timeout,
            deflate,
            closed: false,
            cancel: CancelToken::new(),
            armed: None,
        };
        client.pump()?;
        Ok(client)
    }

    /// The underlying file descriptor.
    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// Whether the connection has been closed by either side.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The shared cancellation handle for this connection's pending reads.
    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.cancel)
    }

    /// Send a complete application message, masked and compressed if negotiated.
    pub async fn send(&mut self, msg: &WsMessage) -> io::Result<()> {
        let frame = self.message_frame(msg.opcode(), msg.as_bytes())?;
        self.send_raw(&frame).await
    }

    /// Send a masked text message.
    pub async fn send_text(&mut self, text: &str) -> io::Result<()> {
        let frame = self.message_frame(OP_TEXT, text.as_bytes())?;
        self.send_raw(&frame).await
    }

    /// Send a masked binary message.
    pub async fn send_binary(&mut self, bytes: &[u8]) -> io::Result<()> {
        let frame = self.message_frame(OP_BINARY, bytes)?;
        self.send_raw(&frame).await
    }

    /// Send a ping control frame.
    pub async fn send_ping(&mut self, payload: &[u8]) -> io::Result<()> {
        let frame = encode_frame(OP_PING, true, payload, Some(mask::fresh_key()));
        self.send_raw(&frame).await
    }

    /// Send a close control frame (does not wait for the peer's echo).
    pub async fn close(&mut self, code: Option<u16>, reason: &str) -> io::Result<()> {
        let payload = close_payload(code, reason);
        let frame = encode_frame(OP_CLOSE, true, &payload, Some(mask::fresh_key()));
        self.closed = true;
        self.send_raw(&frame).await
    }

    /// Await the next inbound event, auto-answering pings.
    pub async fn recv(&mut self) -> io::Result<Incoming> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                if let Incoming::Ping(payload) = &event {
                    self.send_pong(payload).await?;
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

    /// Cancel any armed receive and wait for it to settle. Call before the
    /// descriptor is closed so no op is left naming a closed fd.
    pub async fn shutdown(&mut self) {
        self.closed = true;
        if let Some(op) = self.armed.take() {
            cancel_and_reap(&self.reactor, op).await;
        }
    }

    async fn send_pong(&mut self, payload: &[u8]) -> io::Result<()> {
        let frame = encode_frame(OP_PONG, true, payload, Some(mask::fresh_key()));
        self.send_raw(&frame).await
    }

    fn message_frame(&self, opcode: u8, payload: &[u8]) -> io::Result<Vec<u8>> {
        let mask = Some(mask::fresh_key());
        if !self.deflate {
            return Ok(encode_frame(opcode, true, payload, mask));
        }
        let compressed = permessage_deflate::compress(payload).map_err(to_io)?;
        Ok(encode_frame_rsv1(opcode, true, &compressed, mask, true))
    }

    async fn send_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        let deadline = Instant::now() + self.timeout;
        send_all(&self.reactor, &mut self.tx, self.fd, bytes, deadline).await
    }

    async fn fill(&mut self) -> io::Result<()> {
        if self.closed || self.cancel.is_cancelled() {
            self.closed = true;
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "websocket is closed",
            ));
        }
        let deadline = Instant::now() + self.timeout;
        let op = self.reactor.submit_watched(Op::Recv {
            fd: FdRef::raw(self.fd),
        })?;
        self.armed = Some(op);
        self.cancel.track(Some(op));
        let completion = await_op_refs(&self.reactor, op, deadline).await;
        self.armed = None;
        self.cancel.track(None);
        let (completion, refs) = match completion {
            Ok(pair) => pair,
            Err(error) => {
                cancel_and_reap(&self.reactor, op).await;
                return Err(error);
            }
        };
        for r in refs {
            let arena = self.reactor.arena(r.arena);
            self.read
                .extend_from_slice(&arena[r.offset as usize..(r.offset + r.len) as usize]);
            self.reactor.release(r);
        }
        // `Recv` is multishot: cancel it and reap the terminal CQE before
        // returning, so no op is left armed after the read it produced. Anything
        // the receive took off the socket in the cancel window belongs to the
        // stream, so it is appended rather than dropped.
        self.read
            .extend_from_slice(&cancel_and_reap_bytes(&self.reactor, op).await);
        if completion.result <= 0 {
            self.closed = true;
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
            self.reactor.unwatch_op(op);
            let _ = self.reactor.submit(Op::Cancel { target: op });
        }
        sys::close(self.fd);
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

struct HandshakeReply {
    status: u16,
    headers: Headers,
}

async fn read_handshake(
    reactor: &Reactor,
    fd: i32,
    deadline: Instant,
) -> io::Result<(HandshakeReply, Vec<u8>)> {
    let mut buf = Vec::new();
    loop {
        if let Some(end) = find_headers_end(&buf) {
            let head = end + 4;
            let reply = parse_handshake(&buf[..head])?;
            let leftover = buf[head..].to_vec();
            return Ok((reply, leftover));
        }
        recv_into(reactor, fd, &mut buf, deadline).await?;
    }
}

fn parse_handshake(head: &[u8]) -> io::Result<HandshakeReply> {
    let Some((view, _used)) = parse_response(head, true)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "websocket handshake: incomplete head",
        ));
    };
    let mut headers = Headers::with_capacity(view.headers.len());
    for (name, value) in view.headers.iter() {
        headers.append(name.to_string(), value.to_vec());
    }
    Ok(HandshakeReply {
        status: view.status,
        headers,
    })
}

fn find_headers_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

async fn recv_into(
    reactor: &Reactor,
    fd: i32,
    buf: &mut Vec<u8>,
    deadline: Instant,
) -> io::Result<()> {
    let op = reactor.submit_watched(Op::Recv { fd: FdRef::raw(fd) })?;
    let (completion, refs) = await_op_refs(reactor, op, deadline).await?;
    for r in refs {
        let arena = reactor.arena(r.arena);
        buf.extend_from_slice(&arena[r.offset as usize..(r.offset + r.len) as usize]);
        reactor.release(r);
    }
    cancel_and_reap(reactor, op).await;
    if completion.result <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "websocket handshake: peer closed before replying",
        ));
    }
    Ok(())
}

fn to_io(err: WsError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err.to_string())
}
