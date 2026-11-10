//! A reactive HTTPS/1.1 server on the [`rt_ring`] reactor (ADR-0001/0002).
//!
//! `serve` binds a listener and submits a **multishot accept**. Each accepted fd
//! becomes a TLS connection whose rustls state machine is driven over the same
//! ring-native transport the plaintext path uses. Per tick:
//!
//! 1. one completion-queue drain is routed to the accept/recv/send tables,
//! 2. ciphertext is fed to rustls; once the handshake completes, decrypted
//!    plaintext lands **directly in a plaintext-arena slot** and is parsed in
//!    place with [`rt_net::parse_request`] (no payload copy),
//! 3. parsed requests are staged for JS (`dispatch`); the JS handler's responses
//!    are queued back through `respond`, encrypted, laid down in the transmit
//!    arena and submitted as `Op::Send { buf: rt_ring::BufRef }`,
//! 4. SSE subscribers see their source's new value and get an event frame,
//! 5. the connection count is written through [`Signals::set`].
//!
//! Decrypted request bodies are named by a [`rt_ring::BufRef`] into the plaintext arena,
//! so JS aliases them with a `Uint8Array` view — no copy. This mirrors the
//! dispatch model `rt-core` uses for the plaintext server.
//!
//! A [`ServeConfig::plaintext`] server speaks cleartext instead: a connection
//! whose first bytes are the HTTP/2 connection preface is driven by the in-house
//! HTTP/2 state machine (prior-knowledge h2c), and everything else stays HTTP/1.1
//! — the transport is the only difference, so both share this tick path.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::Arc;

use rt_net::{Assembler, ServerSentEvent};
use rt_ring::{FdRef, Op, OpId, Reactor};
use rt_signals::{CellId, Signals};
use rustc_hash::FxHashMap;

use rt_http_common::arena::{self, SlotArena};
use rt_http_common::http2::H2Server;
use rt_http_common::sys;

mod close;
mod config;
mod conn;
mod consume;
mod dispatch;
mod dispatch_fast;
mod handoff;
mod ktls;
mod pump;
mod respond_descriptor;
mod respond_wire;
mod retire;
mod sse;
mod stream;
mod stream_body;
mod stream_ops;
mod stream_stage;
mod tick;
mod tunnel;
mod tx;
mod types;
mod ws;

pub use config::ServeConfig;
pub(crate) use conn::{Conn, FileSend};
pub use conn::Server;
pub use stream::{BodyView, RequestBody, RequestPull};
pub use types::{BodySource, DrainedRequests, ResponseDescriptor, StagedRequest, TickReport};

/// Flags for an accepted socket: nonblocking + close-on-exec, matching the
/// listener's own setup.
pub(crate) const ACCEPT_FLAGS: i32 = libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC;

/// A live connection's stable identifier.
pub type ConnId = u64;

/// TLS handshakes a single tick processes. An RSA signing pass is ~0.2 ms per
/// connection, so an unbounded burst stalls established connections; the rest
/// of the burst is carried into the following ticks.
pub(crate) const HANDSHAKES_PER_TICK: u32 = 16;

/// `-ENOBUFS` (Linux): a multishot `Recv` ended for lack of a free provided
/// buffer. Transient; the connection is still healthy and gets re-armed.
pub(crate) const ENOBUFS: i32 = 105;

/// The application protocol negotiated by ALPN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alpn {
    Http1,
    H2,
}

/// Per-connection HTTP/2 state: the in-house server connection state machine.
pub(crate) struct H2State {
    conn: H2Server,
}

impl H2State {
    pub(crate) fn send_response(&mut self, stream: u32, desc: &ResponseDescriptor) {
        self.conn
            .send_response(stream, desc.status, &desc.headers, &desc.body, desc.sse);
    }

    /// Send an SSE frame to every open stream on this connection.
    pub(crate) fn send_frame_all(&mut self, ev: &ServerSentEvent) {
        self.conn.send_frame_all(ev);
    }
}

pub(crate) struct SseSub {
    cell: CellId,
    last: Option<String>,
}

/// A connection upgraded to WebSocket: its frame assembler, the bytes of a
/// partial frame held across reads, and whether a close has been sent.
pub(crate) struct WsSub {
    asm: Assembler,
    inbuf: Vec<u8>,
    close_sent: bool,
    deflate: bool,
}

impl WsSub {
    fn new(deflate: bool) -> Self {
        let mut asm = Assembler::for_server(rt_net::DEFAULT_MAX_MESSAGE);
        asm.enable_deflate(deflate);
        Self {
            asm,
            inbuf: Vec::new(),
            close_sent: false,
            deflate,
        }
    }
}

/// A connection spliced to a plain TCP upstream after an HTTP/1.1 `Upgrade`.
/// Two threads relay the upstream (blocking std sockets); the engine polls the
/// channels from its tick so a byte never crosses the reactor by callback.
pub(crate) struct TunnelSub {
    stop: std::net::TcpStream,
    to_upstream: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    from_upstream: std::sync::mpsc::Receiver<Vec<u8>>,
}

impl Drop for TunnelSub {
    fn drop(&mut self) {
        // Unblocks both relay threads, including a write stalled on a full
        // socket, so the upstream fd is reclaimed with the connection.
        let _ = self.stop.shutdown(std::net::Shutdown::Both);
    }
}

/// A send currently in flight: its total length and how many bytes are away.
pub(crate) struct Inflight {
    op: OpId,
    total: u32,
    sent: u32,
}

/// How a kTLS connection receives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RxMode {
    /// The multishot provided-buffer ring: one TLS record per completion, but the
    /// read stays armed across requests.
    Multishot,
    /// One plain `recv` into a large slot: several records per completion, and
    /// re-armed after each pump.
    OneShot,
}

/// Which receive policy a server uses. `Adaptive` is the default: stay on the
/// ring, and read with a plain `recv` only while a large request body is in
/// flight, where the record-per-completion cost dominates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RxPolicy {
    Off,
    Always,
    Adaptive,
}

/// `config.json` `tls.ktlsRx` overrides the policy; `multishot` is the escape
/// hatch.
fn rx_policy() -> RxPolicy {
    match rt_paths::string(&["tls", "ktlsRx"]).as_deref() {
        Some("multishot") => RxPolicy::Off,
        Some("oneshot") => RxPolicy::Always,
        _ => RxPolicy::Adaptive,
    }
}

/// Bind an HTTPS server (or a cleartext h2c/HTTP/1.1 server, per
/// [`ServeConfig::plaintext`]) on `reactor` and register its connection-count
/// cell in `signals`.
pub fn serve(
    reactor: Arc<Reactor>,
    config: ServeConfig,
    signals: &mut Signals,
) -> io::Result<Server> {
    let (listener, local, accept_op) = bind(&reactor, &config)?;
    assemble(
        reactor,
        config,
        signals,
        Some(listener),
        Some(accept_op),
        Some(local),
        None,
    )
}

/// An adopt-only server: no listener and no accept op. Connections arrive over
/// `channel` (the state plane) and are served by this runtime's handler.
pub fn serve_adopt(
    reactor: Arc<Reactor>,
    config: ServeConfig,
    signals: &mut Signals,
    channel: String,
) -> io::Result<Server> {
    assemble(reactor, config, signals, None, None, None, Some(channel))
}

fn bind(reactor: &Arc<Reactor>, config: &ServeConfig) -> io::Result<(RawFd, SocketAddr, OpId)> {
    let listener = sys::tcp_listen(config.bind, config.backlog, config.reuse_port)?;
    let local = sys::local_addr(listener)?;
    let accept_op = match reactor.submit(Op::Accept {
        fd: FdRef::raw(listener),
        multishot: true,
        flags: ACCEPT_FLAGS,
    }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(listener);
            return Err(e);
        }
    };
    Ok((listener, local, accept_op))
}

fn assemble(
    reactor: Arc<Reactor>,
    config: ServeConfig,
    signals: &mut Signals,
    listener: Option<RawFd>,
    accept_op: Option<OpId>,
    local: Option<SocketAddr>,
    adopt_channel: Option<String>,
) -> io::Result<Server> {
    let recv_arena = arena::ensure_recv_arena(&reactor)?;
    let recv_arena = reactor.recv_arena().unwrap_or(recv_arena);
    let recv_base = reactor.arena_ptr(recv_arena) as usize;
    let (tls_config, resolver) = match config.build()? {
        Some((config, resolver)) => (Some(config), Some(resolver)),
        None => (None, None),
    };
    let tls_buffer_limit = config.buffer_limit();
    let ktls =
        config.ktls.unwrap_or_else(rt_http_common::tls::ktls_available) && rt_http_common::tls::ktls::available();
    let ktls_eager = config.ktls == Some(true) || rt_http_common::tls::ktls_eager();
    let (plain_slots, tx_slots) = config.arena_slots_count();
    let plain = SlotArena::new(Arc::clone(&reactor), arena::PLAIN_SLOT, plain_slots)?;
    let tx = SlotArena::new(Arc::clone(&reactor), arena::TX_SLOT, tx_slots)?;
    let connection_cell = signals.alloc(0u32);

    Ok(Server {
        reactor,
        config: tls_config,
        tls_buffer_limit,
        resolver,
        identity_specs: config.identities().to_vec(),
        default_spec: config.default_identity().cloned(),
        listener,
        accept_op,
        adopt_channel,
        accepting: true,
        local,
        plain,
        tx,
        upload: None,
        body_slots_live: HashSet::new(),
        stream_body_slots: FxHashMap::default(),
        buffered_body_slots: FxHashMap::default(),
        ktls_eager,
        recv_arena,
        recv_base,
        ktls_rx: None,
        ktls_rx_policy: rx_policy(),
        rx_rearm: Vec::new(),
        conns: FxHashMap::default(),
        recv_index: FxHashMap::default(),
        send_index: FxHashMap::default(),
        closing: BTreeMap::new(),
        armed_recv: HashSet::new(),
        force_retired: 0,
        next_id: 1,
        connection_cell,
        count: 0,
        published: 0,
        pending: Vec::new(),
        dispatched: 0,
        retired_heads: Vec::new(),
        pending_conns: Vec::new(),
        pending_stream: Vec::new(),
        scratch: Vec::new(),
        ws_out: Vec::new(),
        flushq: Vec::new(),
        flushq_next: Vec::new(),
        repump: Vec::new(),
        accept_scratch: Vec::new(),
        touched_scratch: Vec::new(),
        eof_scratch: Vec::new(),
        rearm_scratch: Vec::new(),
        send_scratch: Vec::new(),
        refs_scratch: Vec::new(),
        h2_active: false,
        sse_active: false,
        handshake_budget: 0,
        close_scratch: Vec::new(),
        ws_events: Vec::new(),
        ws_scratch: Vec::new(),
        adopted_ws: Vec::new(),
        request_streams: stream::RequestStreams::new(),
        next_request_stream: 1,
        tunnel_active: false,
        ktls,
        ktls_switches: 0,
        rx_switches: 0,
    })
}

/// Set a connection's pending-output flag and add it to the flush queue once.
pub(crate) fn note_output(flushq: &mut Vec<ConnId>, conn: &mut Conn) {
    conn.dirty = true;
    if !conn.queued {
        conn.queued = true;
        flushq.push(conn.id);
    }
}

#[cfg(test)]
mod tests;
