use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::os::fd::{OwnedFd, RawFd};
use std::path::PathBuf;
use std::sync::Arc;

use rt_net::{Assembler, Incoming};
use rt_ring::{ArenaId, BufRef, OpId, Reactor};
use rt_signals::CellId;

use self::listen::Listener;

mod conn;
mod dispatch;
mod file;
pub(crate) mod http_ws;
mod lifecycle;
mod listen;
mod recv;
mod request_stream;
mod sse;
mod threaded;
mod tick;
mod tx;
mod ws;
mod ws_handoff;

pub(crate) use threaded::AcceptPool;

/// The most bytes one streaming response may have queued (accumulating or
/// in flight) before JS stops pulling. A send completion reopens the window.
const STREAM_WINDOW: usize = 256 * 1024;

/// Where a [`NetServer`] listens.
#[derive(Debug, Clone)]
pub(crate) enum NetBind {
    Tcp(SocketAddr),
    Unix(PathBuf),
}

/// A live connection owned by a [`NetServer`]. `socket` owns the accepted fd (a
/// TCP or Unix stream); it closes on drop.
pub(crate) struct ConnState {
    id: u64,
    socket: OwnedFd,
    recv_op: OpId,
    /// Stitch buffer for requests that span receive slots (the documented copy).
    inbuf: Vec<u8>,
    /// Outgoing byte segments, in order: a response's head then its body.
    segments: VecDeque<Segment>,
    /// The transmit slot currently being filled for this connection. Pipelined
    /// responses queued in one tick append here, so they leave as far fewer
    /// `send`s (one segment) instead of one per response. Emitted as a segment
    /// before any non-Tx segment and at flush.
    open_tx: Option<OpenTx>,
    /// Segments submitted to the ring, awaiting completion, in submission order.
    /// More than one may be outstanding so a connection's queued output leaves
    /// in a single tick rather than one segment per tick.
    inflight: VecDeque<Inflight>,
    keep_alive: bool,
    read_closed: bool,
    close_after_flush: bool,
    /// Tick epoch in which this connection was last queued for a read pump;
    /// dedups a connection's recv completions in one drain without a scan.
    touched: u64,
    /// Set once this connection has been upgraded to `text/event-stream`.
    sse: Option<SseSub>,
    /// Set once this connection has been upgraded to WebSocket.
    ws: Option<WsSub>,
    /// The in-progress streaming HTTP/1.1 request body, if any.
    req_body: Option<rt_net::H1Body>,
    /// Whether the transport read is stopped because that body's buffer is full.
    read_paused: bool,
}

/// One piece of a response to put on the wire, sent in order.
pub(crate) enum Segment {
    /// A range of a transmit-arena slot (heads, inline bodies, SSE frames).
    Tx { slot: u32, offset: u32, len: u32 },
    /// A range of an **external** arena: a JS buffer registered by
    /// `op_net_body_register`, or an `mmap`'d file body. Sent in place from the
    /// caller's memory; the reactor never copies it.
    Ext {
        arena: u32,
        offset: u32,
        len: u32,
        cleanup: Option<ExtCleanup>,
    },
}

impl ConnState {
    /// Bytes of response output queued for this connection: the open slot, the
    /// segments awaiting submission, and the unsent tail of in-flight sends.
    fn queued_bytes(&self) -> usize {
        let open = self.open_tx.as_ref().map_or(0, |o| o.used as usize);
        let segments: usize = self.segments.iter().map(Segment::wire_len).sum();
        let inflight: usize = self
            .inflight
            .iter()
            .map(|i| (i.total - i.sent) as usize)
            .sum();
        open + segments + inflight
    }
}

impl Segment {
    fn wire_len(&self) -> usize {
        match self {
            Segment::Tx { len, .. } | Segment::Ext { len, .. } => *len as usize,
        }
    }
}

/// A response body plan: inline JS bytes (copied into the tx arena), a range of
/// an external arena (a JS buffer or an `mmap`'d file — sent in place), or a
/// file path (opened + mmap'd, then sent in place).
pub(crate) enum BodyPlan {
    None,
    Ext { arena: u32, offset: u32, len: u32 },
    File { path: String },
}

/// Resources to release when an external file segment completes.
pub(crate) struct ExtCleanup {
    fd: RawFd,
    ptr: *mut u8,
    len: usize,
}

/// A transmit slot being filled for a connection, not yet emitted as a segment.
pub(crate) struct OpenTx {
    slot: u32,
    used: u32,
}

/// The send currently in flight.
pub(crate) struct Inflight {
    op: OpId,
    kind: SegKind,
    /// Resources to release when this segment completes (file mappings only).
    cleanup: Option<ExtCleanup>,
    /// Bytes of the segment already sent.
    sent: u32,
    /// Total bytes of the segment.
    total: u32,
}

#[derive(Clone, Copy)]
pub(crate) enum SegKind {
    Tx { slot: u32 },
    Ext { arena: u32, offset: u32 },
}

/// An SSE subscription: the source cell and the last frame written.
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
}

impl WsSub {
    fn new() -> Self {
        let asm = Assembler::for_server(rt_net::DEFAULT_MAX_MESSAGE);
        Self {
            asm,
            inbuf: Vec::new(),
            close_sent: false,
        }
    }
}

/// Where a parsed request's body lives.
pub(crate) enum BodyRef {
    /// Zero-copy: a sub-range of a receive-arena [`BufRef`].
    Ref(BufRef),
    /// The request spanned receive slots and was stitched (a copy).
    Owned(Vec<u8>),
    /// No body.
    Empty,
}

/// A parsed request awaiting the JS handler's response.
pub(crate) struct PendingRequest {
    conn: u64,
    keep_alive: bool,
    head: HeadRef,
    body: BodyRef,
    /// A single-use native id when the body is streamed (`None` when buffered).
    body_stream: Option<u32>,
}

/// The raw request head (request line + headers + CRLF), borrowed from the recv
/// arena on the common path and owned only when a request spanned receive slots.
/// The compact blob points JS at these bytes instead of materializing a `String`
/// per field; JS parses them lazily (CONTRACTS §7 is unaffected).
pub(crate) enum HeadRef {
    Arena { arena: u32, off: u32, len: u32 },
    Owned(Vec<u8>),
}

/// A bound HTTP/1.1 server owned by `rt-core`, zero-copy on the recv/read path.
///
/// It uses `rt_net`'s public parser ([`rt_net::parse_request`]), response
/// serializer ([`rt_net::Response`]) and SSE types ([`rt_net::SseSource`],
/// [`rt_net::ServerSentEvent`]) for the wire format, but the request handler is
/// the *JS* `serve(config, handler)` function. Rather than invoking Rust
/// [`rt_net::Handler`] code during the tick (which cannot call JS without a V8
/// scope), the tick stages parsed requests — their bodies named by a [`BufRef`]
/// into the receive arena — and hands them to JS through `op_net_dispatch`; JS
/// runs the user handler and returns response descriptors through
/// `op_net_respond`. **One CQ drain ⇒ one batch** still holds: the loop glue runs
/// dispatch/respond inside the same tick `batch()` (contracts.md §4).
pub(crate) struct NetServer {
    reactor: Arc<Reactor>,
    /// The bound listener, kept so the listening fd stays open and so a
    /// terminated multishot accept can be re-armed. `None` for an adopt-only
    /// server (one that serves connections handed in over an
    /// [`rt_ring::net::handoff`] channel instead of a listener).
    listener: Option<Listener>,
    accept_op: Option<OpId>,
    pub(crate) port: u16,
    unix_path: Option<PathBuf>,
    /// When set, this server polls the named handoff channel each tick and adopts
    /// every connection a peer passes in (`serve({ adopt: "name" })`).
    adopt_channel: Option<String>,
    /// When set, every accepted connection is immediately detached and passed to
    /// the named handoff channel (`serve({ passTo: "name" })`) — a pure acceptor
    /// that never reads a request, so the worker sees the bytes intact.
    pass_to: Option<String>,
    /// Transmit arena: response and SSE-frame bytes are built here and sent as
    /// [`BufRef`]s, so the kernel reads them in place (contracts.md §7 TX).
    tx_arena: ArenaId,
    tx_slot: usize,
    tx_free: Vec<u32>,
    /// Connections indexed directly by id (a slab, not a hash map): ids are
    /// handed out sequentially, so a `Vec<Option<ConnState>>` gives O(1) access
    /// with no hashing on the per-request path. Freed slots are reused.
    conns: Vec<Option<ConnState>>,
    free_ids: Vec<u64>,
    recv_index: HashMap<OpId, u64>,
    send_index: HashMap<OpId, u64>,
    next_id: u64,
    connection_cell: CellId,
    pub(crate) count: u32,
    published: u32,
    /// Per-drain epoch, stamped on each connection the tick queues for a read
    /// pump so a fan of recv completions touches each connection once.
    epoch: u64,
    /// Requests parsed since the last `op_net_dispatch`, in arrival order.
    pending: Vec<PendingRequest>,
    /// Request bodies currently exposed to JS as streams.
    request_streams: BTreeMap<u32, rt_net::ReqStream>,
    next_request_stream: u32,

    /// Connections whose transmit accumulator was touched this tick; only these
    /// need a flush, so the tick does not scan every live connection.
    dirty: Vec<u64>,
    /// Number of connections currently streaming SSE, so `flush_sse` can skip
    /// its whole-connection scan when there are none (the common case).
    sse_subs: usize,
    /// Receive refs held for the current tick. Ephemeral: released at the start
    /// of the next tick, so a JS view over them is valid for one tick
    /// (contracts.md §7).
    held_recv: Vec<BufRef>,
    /// Scratch for `Reactor::take_refs_into` (avoids a `Vec` per request).
    refs_scratch: Vec<BufRef>,
    /// Scratch for building response heads before copying them into tx slots.
    out_scratch: Vec<u8>,
    /// Per-tick work lists, reused across ticks to avoid an allocation per drain.
    accept_scratch: Vec<RawFd>,
    touched_scratch: Vec<u64>,
    eof_scratch: Vec<u64>,
    rearm_scratch: Vec<u64>,
    send_scratch: Vec<(u64, OpId, i32)>,
    /// External arenas whose send completed; rt-core drops their pinned V8
    /// buffers (and any file mapping was already released here).
    released_ext: Vec<ArenaId>,
    /// WebSocket frames decoded this tick, drained by `take_ws_events`.
    ws_events: Vec<(u64, Incoming)>,
    /// Scratch for a connection's frame assembler, reused across reads.
    ws_scratch: Vec<Incoming>,
    /// WebSocket connections adopted this tick over the state plane, for
    /// `server.adopted()` to wrap as `ServerWebSocket`s.
    adopted_ws: Vec<u64>,
}
