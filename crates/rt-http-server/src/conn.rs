use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::Arc;

use rt_net::Incoming;
use rt_ring::{BufRef, FdRef, Op, OpId, Reactor};
use rt_signals::CellId;
use rustc_hash::FxHashMap;

use rt_http_common::arena::SlotArena;
use rt_http_common::sys;
use rt_http_common::tls::{CertResolver, ServerConfig, TlsConn};

use super::retire;
use super::stream;
use super::types::{StagedRequest, TickReport};
use super::{
    handoff, note_output, Alpn, ConnId, H2State, Inflight, RxMode, RxPolicy, SseSub, TunnelSub, WsSub,
    ACCEPT_FLAGS,
};

pub(crate) struct Conn {
    pub(crate) id: ConnId,
    pub(crate) fd: RawFd,
    pub(crate) peer: Option<SocketAddr>,
    /// The rustls connection, or `None` for a cleartext (h2c / HTTP/1.1) conn or
    /// one whose record layer has moved to the kernel.
    pub(crate) tls: Option<TlsConn>,
    /// The handshake has completed and this connection is a kTLS candidate.
    pub(crate) ktls_ready: bool,
    /// An adaptive-mode connection has seen a large body or response, so the
    /// kernel record layer is worth its per-record syscall.
    pub(crate) ktls_wanted: bool,
    /// The switch is in progress: the multishot recv is cancelled, and the
    /// kernel keys are installed once its terminal CQE arrives.
    pub(crate) ktls_arming: bool,
    /// The kernel owns the record layer; `tls` is `None` and `recv` delivers
    /// decrypted plaintext as provided-buffer refs.
    pub(crate) ktls: bool,
    /// A multishot `Recv` is armed for this connection.
    pub(crate) recv_armed: bool,
    /// How this kTLS connection reads: the multishot ring, or one plain `recv`
    /// into a large slot (several TLS records per completion).
    pub(crate) rx_mode: RxMode,
    /// The mode to move to once the in-flight read settles.
    pub(crate) rx_want: RxMode,
    /// A cancel is in flight to change `rx_mode`.
    pub(crate) rx_switching: bool,
    /// The currently armed read is a one-shot `recv` into `ktls_rx_slot`.
    pub(crate) rx_armed_one_shot: bool,
    /// Slot in the server's one-shot receive arena when this kTLS connection
    /// receives with a plain `recv` (several records per completion) instead of
    /// the multishot provided-buffer ring.
    pub(crate) ktls_rx_slot: Option<u32>,
    /// Bytes the last one-shot recv delivered into `ktls_rx_slot`.
    pub(crate) ktls_rx_len: usize,
    /// No decrypted plaintext is left buffered inside rustls.
    pub(crate) plain_drained: bool,
    pub(crate) recv_op: OpId,
    /// Ciphertext refs received from the kernel but not yet fed to rustls.
    pub(crate) cipher: VecDeque<BufRef>,
    pub(crate) cipher_off: usize,
    /// Plaintext arena slot rustls decrypts into.
    pub(crate) rx_slot: u32,
    /// Ciphertext transmit arena slot, holding `tx_len` pending bytes.
    pub(crate) tx_slot: u32,
    pub(crate) tx_len: usize,
    pub(crate) inflight: Option<Inflight>,
    /// Stitching buffer, used only when a request spans plaintext slots.
    pub(crate) inbuf: Vec<u8>,
    /// A staged request head references `rx_slot`, so the current burst must not
    /// read into it again before dispatch.
    pub(crate) head_pinned: bool,
    /// Set while this connection still has transport work the last pump could
    /// not finish (queued ciphertext, a full plaintext slot, paused body stream).
    pub(crate) needs_pump: bool,
    /// Set when plaintext or handshake bytes were queued, so the end-of-tick
    /// flush only visits connections that actually have output.
    pub(crate) dirty: bool,
    /// Whether this connection's id is already in the server's flush queue.
    pub(crate) queued: bool,
    /// When a send last completed without progress (retryable backpressure).
    /// Used to bound retries without busy-looping the ring.
    pub(crate) send_stall: Option<std::time::Instant>,
    pub(crate) read_closed: bool,
    pub(crate) close_after_flush: bool,
    pub(crate) requests: u64,
    pub(crate) sse: Option<SseSub>,
    /// Set once this connection has been upgraded to WebSocket.
    pub(crate) ws: Option<WsSub>,
    /// Negotiated ALPN, set once the handshake completes (or, cleartext, once
    /// the first bytes classify the connection as h2c or HTTP/1.1).
    pub(crate) alpn: Option<Alpn>,
    /// HTTP/2 state, present when `alpn == Some(Alpn::H2)`.
    pub(crate) h2: Option<H2State>,
    /// Queued outgoing plaintext not yet accepted by rustls, or cleartext not
    /// yet moved into the transmit slot. `out_off` is the first unconsumed byte;
    /// a cursor keeps a large body from being memmoved once per slot.
    pub(crate) out: Vec<u8>,
    pub(crate) out_off: usize,
    /// Bytes read while classifying a cleartext connection's first data.
    pub(crate) preface: Vec<u8>,
    /// The in-progress streaming HTTP/1.1 request body, if any.
    pub(crate) req_body: Option<stream::H1Body>,
    /// Set once this connection was spliced to a raw upstream.
    pub(crate) tunnel: Option<TunnelSub>,
    /// The body of a file response, sent after the header record.
    pub(crate) file_send: Option<FileSend>,
}

impl Conn {
    /// Plaintext bytes still waiting for the transport.
    pub(crate) fn pending_out(&self) -> usize {
        self.out.len() - self.out_off
    }

    /// Retire `n` bytes from the front of `out`, releasing the buffer once it is
    /// fully consumed.
    pub(crate) fn consume_out(&mut self, n: usize) {
        self.out_off += n;
        if self.out_off == self.out.len() {
            self.out.clear();
            self.out_off = 0;
        }
    }
}

/// A file response in progress. `sendfile` hands page-cache pages straight to the
/// kernel record layer, so no part of the body is ever mapped or copied through
/// user space.
pub(crate) struct FileSend {
    pub(crate) file: std::fs::File,
    pub(crate) offset: libc::off_t,
    pub(crate) len: usize,
    pub(crate) sent: usize,
}

impl FileSend {
    pub(crate) fn from_path(path: &std::path::Path) -> io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let len = file.metadata()?.len() as usize;
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty file"));
        }
        Ok(Self {
            file,
            offset: 0,
            len,
            sent: 0,
        })
    }

    pub(crate) fn remaining(&self) -> usize {
        self.len - self.sent
    }

    pub(crate) fn fd(&self) -> RawFd {
        std::os::fd::AsRawFd::as_raw_fd(&self.file)
    }
}

/// An HTTPS server bound to a listener on the reactor.
pub struct Server {
    pub(crate) reactor: Arc<Reactor>,
    /// The TLS server config, or `None` for a cleartext (h2c / HTTP/1.1) server.
    pub(crate) config: Option<ServerConfig>,
    /// Plaintext bytes rustls may buffer for each connection.
    pub(crate) tls_buffer_limit: usize,
    /// The live certificate resolver, shared with the `ServerConfig`. Reloading
    /// swaps the set it reads; the listener and open connections are untouched.
    pub(crate) resolver: Option<Arc<CertResolver>>,
    /// The identity specs, kept so `reload` can re-read file-backed PEMs.
    pub(crate) identity_specs: Vec<rt_http_common::tls::CertIdentity>,
    pub(crate) default_spec: Option<rt_http_common::tls::CertIdentity>,
    pub(crate) listener: Option<RawFd>,
    pub(crate) accept_op: Option<OpId>,
    /// A state-plane channel this server adopts connections from (no listener).
    pub(crate) adopt_channel: Option<String>,
    /// Cleared by [`Server::shutdown`]; accepted fds are then closed unserved.
    pub(crate) accepting: bool,
    pub(crate) local: Option<SocketAddr>,
    pub(crate) plain: SlotArena,
    pub(crate) tx: SlotArena,
    /// Arena-backed request bodies, created on first use. A whole body that fits
    /// a slot is handed to JS as a view instead of a fresh V8 buffer.
    pub(crate) upload: Option<SlotArena>,
    /// Body slots currently handed out, so a release is idempotent whether it
    /// comes from the request lifecycle or from JS.
    pub(crate) body_slots_live: HashSet<u32>,
    /// Body slot held by a streamed body, keyed by request-stream id.
    pub(crate) stream_body_slots: FxHashMap<u32, u32>,
    /// Body slot held by a buffered body, keyed by connection (one body per
    /// HTTP/1.1 connection in flight).
    pub(crate) buffered_body_slots: FxHashMap<ConnId, u32>,
    /// Install kTLS at handshake instead of waiting for a large body/response
    /// (`config.json` `tls.ktls: "eager"` or `ServeConfig::ktls(true)`).
    pub(crate) ktls_eager: bool,
    /// The provided-buffer receive arena and its stable base address.
    pub(crate) recv_arena: rt_ring::ArenaId,
    pub(crate) recv_base: usize,
    /// Large receive buffers for kTLS connections that receive with a plain
    /// `recv`, created on first use. A slot holds several TLS records, which is
    /// what lets one completion cover more than one record.
    pub(crate) ktls_rx: Option<SlotArena>,
    pub(crate) ktls_rx_policy: RxPolicy,
    /// Connections whose one-shot recv must be re-armed after their pump.
    pub(crate) rx_rearm: Vec<ConnId>,
    pub(crate) conns: FxHashMap<ConnId, Conn>,
    pub(crate) recv_index: FxHashMap<OpId, ConnId>,
    pub(crate) send_index: FxHashMap<OpId, ConnId>,
    /// Connections past `close_conn`, surviving until their owned ops settle.
    pub(crate) closing: BTreeMap<ConnId, retire::DyingConn>,
    /// Recv ops still armed (their terminal CQE has not been reaped).
    pub(crate) armed_recv: HashSet<OpId>,
    /// Connections force-retired because an op never settled.
    pub(crate) force_retired: u64,
    pub(crate) next_id: ConnId,
    pub(crate) connection_cell: CellId,
    pub(crate) count: u32,
    pub(crate) published: u32,
    pub(crate) pending: Vec<StagedRequest>,
    /// How many of `pending` have already been handed to JS by `dispatch`.
    pub(crate) dispatched: usize,
    /// Head slots copied for staged requests, freed on the next dispatch after
    /// JS has copied their bytes.
    pub(crate) retired_heads: Vec<u32>,
    /// Staging id of each pending request's connection, in order.
    pub(crate) pending_conns: Vec<ConnId>,
    /// HTTP/2 stream id of each pending request (`None` for HTTP/1.1).
    pub(crate) pending_stream: Vec<Option<u32>>,
    pub(crate) scratch: Vec<u8>,
    /// Reused plaintext batch for outbound WebSocket frames on a connection.
    pub(crate) ws_out: Vec<u8>,
    /// Connections with output waiting for the transmit arena, in arrival order.
    pub(crate) flushq: Vec<ConnId>,
    /// The other half of `flushq`, swapped each flush so neither reallocates.
    pub(crate) flushq_next: Vec<ConnId>,
    /// Connections whose previous pump stopped early, to revisit next tick.
    pub(crate) repump: Vec<ConnId>,
    /// Per-tick routing scratch, reused across ticks.
    pub(crate) accept_scratch: Vec<RawFd>,
    pub(crate) touched_scratch: Vec<ConnId>,
    pub(crate) eof_scratch: Vec<ConnId>,
    pub(crate) rearm_scratch: Vec<ConnId>,
    pub(crate) send_scratch: Vec<(ConnId, OpId, i32)>,
    /// Reused buffer for a completed `Recv`'s ciphertext refs.
    pub(crate) refs_scratch: Vec<rt_ring::BufRef>,
    /// Sticky: an HTTP/2 connection exists, so the h2 output pass must run.
    pub(crate) h2_active: bool,
    /// Sticky: an SSE subscriber exists, so the event pass must run.
    pub(crate) sse_active: bool,
    /// Remaining handshakes this tick may run; spreads a connect burst so
    /// request traffic is not stalled behind one long signing pass.
    pub(crate) handshake_budget: u32,
    pub(crate) close_scratch: Vec<ConnId>,
    /// WebSocket frames decoded this tick, drained by [`Server::take_ws_events`].
    pub(crate) ws_events: Vec<(ConnId, Incoming)>,
    /// Scratch for a connection's frame assembler, reused across reads.
    pub(crate) ws_scratch: Vec<Incoming>,
    /// Connections adopted this tick in WebSocket state, for `server.adopted()`.
    pub(crate) adopted_ws: Vec<ConnId>,
    /// Request bodies currently exposed to JS as streams.
    pub(crate) request_streams: stream::RequestStreams,
    pub(crate) next_request_stream: u32,
    /// Sticky: a spliced connection exists, so the relay pass must run.
    pub(crate) tunnel_active: bool,
    /// Whether this host can move TLS record processing into the kernel.
    pub(crate) ktls: bool,
    /// Connections successfully moved onto the kernel record layer.
    pub(crate) ktls_switches: u64,
    /// Connections that moved between the multishot ring and a one-shot receive.
    pub(crate) rx_switches: u64,
}

impl Server {
    /// Mark `conn` as having output to flush and enqueue it once.
    pub(crate) fn mark_output(&mut self, conn: &mut Conn) {
        note_output(&mut self.flushq, conn);
    }

    /// Queue a connection whose previous pump stopped early.
    pub(crate) fn mark_repump(&mut self, conn: &mut Conn) {
        if !conn.needs_pump {
            conn.needs_pump = true;
            self.repump.push(conn.id);
        }
    }

    /// Re-arm the multishot accept after it terminated. Retryable errors
    /// (`ECONNABORTED`, descriptor/memory pressure) leave the listener healthy.
    /// Only a failed submission is terminal for accepting; the listening fd stays
    /// open so a later reload can replace the server.
    pub(crate) fn rearm_accept(&mut self, report: &mut TickReport) {
        let Some(listener) = self.listener else {
            self.accept_op = None;
            return;
        };
        match self.reactor.submit(Op::Accept {
            fd: FdRef::raw(listener),
            multishot: true,
            flags: ACCEPT_FLAGS,
        }) {
            Ok(op) => self.accept_op = Some(op),
            Err(error) => {
                self.accept_op = None;
                self.accepting = false;
                report.errors += 1;
                eprintln!("jsrex: http listener accept re-arm failed: {error}");
            }
        }
    }

    /// Contain a per-connection failure: one bad connection must never abort a
    /// tick or stop the other connections from flushing. The connection is
    /// dropped now, or as soon as its transmit slot is no longer in flight.
    pub(crate) fn fail_conn(&mut self, cid: ConnId, report: &mut TickReport) {
        report.errors += 1;
        let Some(conn) = self.conns.get_mut(&cid) else {
            return;
        };
        conn.dirty = false;
        conn.needs_pump = false;
        conn.close_after_flush = true;
        conn.read_closed = true;
        if conn.inflight.is_none() {
            self.close_conn(cid, report);
        }
    }

    /// How many connections were force-retired because an owned op never
    /// produced a terminal CQE before the close deadline.
    pub fn force_retired(&self) -> u64 {
        self.force_retired
    }

    /// Whether this server's adopt channel has been closed by its sender.
    pub fn adopt_channel_closed(&self) -> bool {
        self.adopt_channel
            .as_deref()
            .is_some_and(handoff::is_closed)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(channel) = &self.adopt_channel {
            handoff::mark_closed(channel);
        }
        self.begin_shutdown();
        self.flush_shutdown();
        if let Some(accept_op) = self.accept_op {
            let _ = self.reactor.submit(Op::Cancel { target: accept_op });
        }
        for conn in self.conns.values() {
            let _ = self.reactor.submit(Op::Cancel {
                target: conn.recv_op,
            });
            if let Some(inf) = &conn.inflight {
                let _ = self.reactor.submit(Op::Cancel { target: inf.op });
            }
            for r in &conn.cipher {
                self.reactor.release(*r);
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
            for r in &dying.conn.cipher {
                self.reactor.release(*r);
            }
            sys::close(dying.conn.fd);
        }
        if let Some(listener) = self.listener {
            sys::close(listener);
        }
    }
}
