use crate::engine::{RECV_COUNT, RECV_SLOT, TX_COUNT, TX_SLOT};
use rt_ring::FdRef;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use rt_ring::{ArenaId, Op, OpId, Reactor};
use rt_signals::Signals;

use super::listen::{bind_listener, Listener};
use super::{NetBind, NetServer};

impl NetServer {
    /// Bind a listener (TCP or Unix), register the transmit arena, and submit
    /// the multishot accept. When `reuse_port` is set, the TCP listener is bound
    /// with `SO_REUSEPORT` (via `rt-ring`) so a pool of runtimes can share it.
    pub(crate) fn new(
        reactor: Arc<Reactor>,
        bind: NetBind,
        reuse_port: bool,
        signals: &mut Signals,
    ) -> io::Result<Self> {
        let (listener, port, unix_path) = bind_listener(bind, reuse_port)?;
        let accept_op = reactor.submit(Op::Accept {
            fd: FdRef::raw(listener.as_raw_fd()),
            multishot: true,
            flags: 0,
        })?;
        Self::build(
            reactor,
            Some(listener),
            Some(accept_op),
            port,
            unix_path,
            None,
            None,
            signals,
        )
    }

    /// A **dispatcher** server: it binds a listener but never reads a request.
    /// Every accepted connection is detached and sent over `channel`, so a worker
    /// adopts the raw socket with the request bytes still queued
    /// (`serve({ passTo: "name" })`).
    pub(crate) fn dispatch_server(
        reactor: Arc<Reactor>,
        bind: NetBind,
        reuse_port: bool,
        channel: String,
        signals: &mut Signals,
    ) -> io::Result<Self> {
        rt_ring::net::handoff::open(&channel)?;
        let (listener, port, unix_path) = bind_listener(bind, reuse_port)?;
        let accept_op = reactor.submit(Op::Accept {
            fd: FdRef::raw(listener.as_raw_fd()),
            multishot: true,
            flags: 0,
        })?;
        Self::build(
            reactor,
            Some(listener),
            Some(accept_op),
            port,
            unix_path,
            None,
            Some(channel),
            signals,
        )
    }

    /// An adopt-only server: it binds no listener. Each tick it polls the named
    /// handoff channel ([`rt_ring::net::handoff`]) and adopts any connection a
    /// peer passed in, serving it through the same dispatch/respond path — the
    /// `serve({ adopt: "name" })` JS surface.
    pub(crate) fn adopt_server(
        reactor: Arc<Reactor>,
        channel: String,
        signals: &mut Signals,
    ) -> io::Result<Self> {
        rt_ring::net::handoff::open(&channel)?;
        Self::build(reactor, None, None, 0, None, Some(channel), None, signals)
    }

    pub(crate) fn build(
        reactor: Arc<Reactor>,
        listener: Option<Listener>,
        accept_op: Option<OpId>,
        port: u16,
        unix_path: Option<PathBuf>,
        adopt_channel: Option<String>,
        pass_to: Option<String>,
        signals: &mut Signals,
    ) -> io::Result<Self> {
        reactor.ensure_recv_arena(RECV_SLOT, RECV_COUNT)?;
        let tx_arena = reactor.register_plain_arena(TX_SLOT, TX_COUNT)?;
        let connection_cell = signals.alloc(0u32);
        Ok(Self {
            reactor,
            listener,
            accept_op,
            port,
            unix_path,
            adopt_channel,
            pass_to,
            tx_arena,
            tx_slot: TX_SLOT,
            tx_free: (0..TX_COUNT as u32).rev().collect(),
            conns: Vec::new(),
            free_ids: Vec::new(),
            recv_index: HashMap::new(),
            send_index: HashMap::new(),
            next_id: 1,
            connection_cell,
            count: 0,
            published: 0,
            epoch: 0,
            pending: Vec::new(),
            request_streams: BTreeMap::new(),
            next_request_stream: 1,
            dirty: Vec::new(),
            sse_subs: 0,
            held_recv: Vec::new(),
            refs_scratch: Vec::new(),
            out_scratch: Vec::new(),
            accept_scratch: Vec::new(),
            touched_scratch: Vec::new(),
            eof_scratch: Vec::new(),
            rearm_scratch: Vec::new(),
            send_scratch: Vec::new(),
            released_ext: Vec::new(),
            ws_events: Vec::new(),
            ws_scratch: Vec::new(),
            adopted_ws: Vec::new(),
        })
    }

    /// Re-arm the multishot accept after it terminated for a retryable reason
    /// (a peer aborted before accept, or fd/memory pressure). A failed
    /// submission is terminal: the listener stays open but stops accepting.
    pub(crate) fn rearm_accept(&mut self) {
        let Some(listener) = self.listener.as_ref() else {
            self.accept_op = None;
            return;
        };
        match self.reactor.submit(Op::Accept {
            fd: FdRef::raw(listener.as_raw_fd()),
            multishot: true,
            flags: 0,
        }) {
            Ok(op) => self.accept_op = Some(op),
            Err(error) => {
                self.accept_op = None;
                eprintln!("rt:net: listener accept re-arm failed: {error}");
            }
        }
    }

    /// Whether any connection is currently streaming SSE (so the glue takes the
    /// descriptor fallback for this tick).
    pub(crate) fn has_sse(&self) -> bool {
        self.sse_subs > 0
    }

    /// External arenas whose send completed this tick (for rt-core to drop the
    /// pinned JS buffers).
    pub(crate) fn take_released_ext(&mut self) -> Vec<ArenaId> {
        std::mem::take(&mut self.released_ext)
    }

    /// Settle every connection and release the receive refs held for the tick.
    /// Callers that need the `released_ext` ids teardown produces must run this
    /// before draining them.
    pub(crate) fn settle_all(&mut self) {
        self.settle_connections();
        for r in std::mem::take(&mut self.held_recv) {
            self.reactor.release(r);
        }
    }

    fn settle_connections(&mut self) {
        if let Some(accept_op) = self.accept_op.take() {
            let _ = self.reactor.submit(Op::Cancel { target: accept_op });
        }
        let ids: Vec<u64> = self.conns.iter().flatten().map(|conn| conn.id).collect();
        for cid in ids {
            let Some(mut conn) = self.ctake(cid) else {
                continue;
            };
            let _ = self.reactor.submit(Op::Cancel {
                target: conn.recv_op,
            });
            NetServer::settle_op(&self.reactor, conn.recv_op);
            for inf in std::mem::take(&mut conn.inflight) {
                self.send_index.remove(&inf.op);
                if NetServer::settle_op(&self.reactor, inf.op) {
                    self.release_inflight(inf);
                }
            }
            self.close_open_tx(&mut conn);
            while let Some(seg) = conn.segments.pop_front() {
                self.release_segment(seg);
            }
        }
    }
}

impl Drop for NetServer {
    fn drop(&mut self) {
        self.settle_all();
        let _ = self.reactor.drop_arena(self.tx_arena);
        if let Some(path) = &self.unix_path {
            let _ = std::fs::remove_file(path);
        }
    }
}
