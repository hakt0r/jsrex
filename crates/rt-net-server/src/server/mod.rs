//! A reactive HTTP/1.1 server on the [`rt_ring`] reactor (ADR-0002: zero-copy).
//!
//! [`serve`] binds a listener and submits a **multishot accept**. Each
//! [`Server::tick`] performs exactly one completion-queue drain, turns accepted
//! fds into [`Connection`]s, parses complete requests **directly out of the
//! receive arena slot** the kernel filled (`httparse` borrows it — no `to_vec`),
//! runs the [`Handler`], serializes each response **straight into a transmit
//! arena slot**, submits it as an `Op::Send { buf: BufRef }`, streams SSE
//! updates the same way, and publishes the connection count through
//! [`rt_signals`] — returning the tick's single update batch.
//!
//! # Copies
//!
//! None on the recv→parse→send hot path for a request/response that fits one
//! arena slot. Two documented exceptions remain:
//!
//! * a request that spans receive buffers is stitched into `ConnState::inbuf`
//!   (an explicit copy), because `httparse` needs a contiguous slice; and
//! * a response body is owned by the producer (`Response::body`), so serializing
//!   it into the slot copies it — the handler's own bytes, not a kernel payload.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::net::SocketAddr;
use std::os::unix::io::{IntoRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use rt_ring::{FdRef, Op, OpId, Reactor};
use rt_signals::{CellId, Signals};

use rt_net_common::arena::{self, TxArena};
use rt_net_common::sys;
use rt_net_common::ws::{Assembler, Incoming};

mod close;
mod config;
mod consume;
mod recv;
mod retire;
mod sse;
mod stream;
mod tx;
mod ws;

#[cfg(test)]
mod tests;

pub use config::{Bind, ConnId, Connection, Handler, ServeConfig, TickReport};
pub use stream::{
    parse_request_head, H1Body, ReqStream, RequestHead, MAX_REQUEST_BUFFER, PULL_LIMIT,
};

struct SseSub {
    cell: CellId,
    last: Option<String>,
}

/// A connection upgraded to WebSocket: its frame assembler and whether a close
/// frame has been sent.
pub(super) struct WsState {
    pub(super) asm: Assembler,
    pub(super) deflate: bool,
    pub(super) close_sent: bool,
}

impl WsState {
    pub(super) fn new(max_message: usize, deflate: bool) -> Self {
        let mut asm = Assembler::for_server(max_message);
        asm.enable_deflate(deflate);
        Self {
            asm,
            deflate,
            close_sent: false,
        }
    }
}

/// One accumulator or in-flight transmit slot.
struct TxSlot {
    slot: u32,
    len: usize,
}

/// A send currently in flight: its slot, total bytes, and how many are away.
struct InflightTx {
    op: OpId,
    slot: u32,
    total: u32,
    sent: u32,
}

struct ConnState {
    id: ConnId,
    fd: RawFd,
    peer: Option<SocketAddr>,
    recv_op: OpId,
    /// Stitching buffer, used only when a request spans receive slots.
    inbuf: Vec<u8>,
    /// Transmit slot being filled (not yet submitted).
    accum: Option<TxSlot>,
    /// Transmit slot handed to the kernel.
    inflight: Option<InflightTx>,
    /// Encoded WebSocket frames whose message exceeds one transmit slot: kept
    /// here and drained into slots by `pump_conn` as sends complete.
    ws_out: Vec<u8>,
    ws_out_pos: usize,
    read_closed: bool,
    close_after_flush: bool,
    requests: u64,
    last_active: Instant,
    sse: Option<SseSub>,
    ws: Option<WsState>,
}

impl ConnState {
    /// Whether every byte queued for this connection has left the process.
    fn tx_idle(&self) -> bool {
        self.accum.is_none() && self.inflight.is_none() && self.ws_out.is_empty()
    }

    /// Whether this connection has sat silent past the keep-alive deadline.
    /// Streaming connections (`SSE`, WebSocket) are long-lived by design.
    fn idle_past(&self, now: Instant) -> bool {
        self.sse.is_none()
            && self.ws.is_none()
            && !self.close_after_flush
            && now.saturating_duration_since(self.last_active) >= recv::KEEPALIVE_TIMEOUT
    }
}

/// An HTTP/1.1 server bound to a listener on the reactor.
pub struct Server<H> {
    reactor: Arc<Reactor>,
    tx: TxArena,
    listener: RawFd,
    accept_op: OpId,
    local: Option<SocketAddr>,
    unix_path: Option<PathBuf>,
    conns: BTreeMap<ConnId, ConnState>,
    recv_index: HashMap<OpId, ConnId>,
    send_index: HashMap<OpId, ConnId>,
    /// Connections past `close_conn`, surviving until their owned ops settle.
    closing: BTreeMap<ConnId, retire::DyingConn>,
    /// Recv ops still armed (their terminal CQE has not been reaped).
    armed_recv: HashSet<OpId>,
    /// Connections force-retired because an op never settled.
    force_retired: u64,
    next_id: ConnId,
    connection_cell: CellId,
    count_value: u32,
    published_count: u32,
    handler: H,
    completions: Vec<rt_ring::Completion>,
    /// WebSocket events decoded by this tick, drained by `take_ws_events`.
    ws_events: Vec<(ConnId, Incoming)>,
    /// Scratch for the frame assembler, reused across reads.
    ws_scratch: Vec<Incoming>,
}

/// Bind a server on `reactor` and register its connection-count cell in
/// `signals`.
pub fn serve<H: Handler>(
    reactor: Arc<Reactor>,
    config: ServeConfig,
    signals: &mut Signals,
    handler: H,
) -> io::Result<Server<H>> {
    let (listener, local, unix_path) = match &config.bind {
        Bind::Tcp(addr) => {
            let fd = sys::tcp_listen_opts(*addr, config.backlog, config.reuse_port)?;
            let local = sys::local_addr(fd)?;
            (fd, Some(local), None)
        }
        Bind::Unix(path) => {
            let fd = sys::unix_listen(path, config.backlog)?;
            (fd, None, Some(path.clone()))
        }
    };
    assemble(reactor, listener, local, unix_path, signals, handler)
}

/// Serve on an **already-bound** listening socket — for example one taken from a
/// [`rt_ring::net::ListenerPool`] so several runtime threads accept on the same
/// `SO_REUSEPORT` port. The server takes ownership of `listener` (closing it on
/// drop). This is the per-thread primitive behind
/// [`serve_threads`](crate::serve_threads).
///
/// The listener must already be bound and listening; `local` is only used to
/// report the address.
pub fn serve_on_fd<H: Handler>(
    reactor: Arc<Reactor>,
    listener: OwnedFd,
    local: Option<SocketAddr>,
    signals: &mut Signals,
    handler: H,
) -> io::Result<Server<H>> {
    assemble(
        reactor,
        listener.into_raw_fd(),
        local,
        None,
        signals,
        handler,
    )
}

/// Shared tail of [`serve`] / [`serve_on_fd`]: set up the arenas, arm the
/// multishot accept, and build the [`Server`]. Takes ownership of `listener`.
fn assemble<H: Handler>(
    reactor: Arc<Reactor>,
    listener: RawFd,
    local: Option<SocketAddr>,
    unix_path: Option<PathBuf>,
    signals: &mut Signals,
    handler: H,
) -> io::Result<Server<H>> {
    arena::ensure_recv_arena(&reactor)?;
    let tx = match TxArena::new(Arc::clone(&reactor), arena::TX_SLOT, arena::TX_COUNT) {
        Ok(tx) => tx,
        Err(e) => {
            sys::close(listener);
            return Err(e);
        }
    };

    let accept_op = match reactor.submit(Op::Accept {
        fd: FdRef::raw(listener),
        multishot: true,
        flags: libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
    }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(listener);
            return Err(e);
        }
    };

    let connection_cell = signals.alloc(0u32);

    Ok(Server {
        reactor,
        tx,
        listener,
        accept_op,
        local,
        unix_path,
        conns: BTreeMap::new(),
        recv_index: HashMap::new(),
        send_index: HashMap::new(),
        closing: BTreeMap::new(),
        armed_recv: HashSet::new(),
        force_retired: 0,
        next_id: 1,
        connection_cell,
        count_value: 0,
        published_count: 0,
        handler,
        completions: Vec::new(),
        ws_events: Vec::new(),
        ws_scratch: Vec::new(),
    })
}

impl<H> Drop for Server<H> {
    fn drop(&mut self) {
        let _ = self.reactor.submit(Op::Cancel {
            target: self.accept_op,
        });
        for conn in self.conns.values() {
            let _ = self.reactor.submit(Op::Cancel {
                target: conn.recv_op,
            });
            if let Some(inf) = &conn.inflight {
                let _ = self.reactor.submit(Op::Cancel { target: inf.op });
            }
            sys::close(conn.fd);
        }
        for dying in self.closing.values() {
            let _ = self.reactor.submit(Op::Cancel {
                target: dying.conn.recv_op,
            });
            if let Some(inf) = &dying.conn.inflight {
                let _ = self.reactor.submit(Op::Cancel { target: inf.op });
            }
            sys::close(dying.conn.fd);
        }
        sys::close(self.listener);
        if let Some(path) = &self.unix_path {
            let _ = std::fs::remove_file(path);
        }
    }
}
