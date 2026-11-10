use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rt_ring::{FdRef, Op, OpId, Reactor};

use rt_http_common::tls::TlsConn;

use super::dispatch::stream_on_conn;
use super::{Alpn, Conn, ConnId, Server, TickReport, WsSub};

const HANDOFF_CAPACITY: usize = 64;
/// Total connections a process may pin across every handoff channel.
const HANDOFF_TOTAL_CAPACITY: usize = 256;
/// A connection nobody adopts is closed after this long, so its fd and TLS
/// state cannot be pinned indefinitely.
const HANDOFF_TTL: Duration = Duration::from_secs(30);
/// Bounded drain passes spent settling a cancelled recv before the fd moves.
const SETTLE_PASSES: usize = 64;

struct PinnedConn {
    conn: HandoffConn,
    deadline: Instant,
}

static REGISTRY: OnceLock<Mutex<HashMap<String, VecDeque<PinnedConn>>>> = OnceLock::new();
static CLOSED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// The user-space half of a stateful connection. Reactor-bound state (`rx_slot`,
/// `tx_slot`, `recv_op`, ciphertext refs, in-flight sends) stays with the sender.
pub(crate) struct HandoffConn {
    pub(crate) fd: OwnedFd,
    pub(crate) peer: Option<SocketAddr>,
    pub(crate) tls: Option<TlsConn>,
    pub(crate) ktls: bool,
    pub(crate) alpn: Option<Alpn>,
    pub(crate) ws: Option<WsSub>,
    pub(crate) inbuf: Vec<u8>,
    pub(crate) out: Vec<u8>,
    pub(crate) preface: Vec<u8>,
    pub(crate) read_closed: bool,
    pub(crate) requests: u64,
}

impl Server {
    /// Detach `cid` from this server's reactor and queue it on `channel` for a
    /// same-process runtime running `serve_adopt`. Refuses (never corrupts) when
    /// any bytes are still buffered or reactor-bound stream state is live. The
    /// recv op is cancelled and reaped before the fd moves (ADR-0007), so the
    /// caller gets either a refusal or a completed move — never a deferred one.
    pub fn pass_connection(&mut self, cid: ConnId, channel: &str) -> io::Result<()> {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Err(unknown_conn(cid));
        };
        self.take_recv_ready(&mut conn);
        if let Err(error) = check_handoff(&conn) {
            self.restore_handoff(cid, conn);
            return Err(error);
        }
        self.forget_pending(cid);
        self.detach_recv(&mut conn);
        self.finish_handoff(conn, channel, &mut TickReport::default());
        Ok(())
    }

    /// Cancel and reap the connection's recv op, releasing payloads nobody will
    /// read. A cancelled op still owns its provided-buffer slot until its
    /// terminal CQE, so the fd must not move before this returns.
    pub(crate) fn detach_recv(&mut self, conn: &mut Conn) {
        let armed = self.armed_recv.remove(&conn.recv_op);
        self.recv_index.remove(&conn.recv_op);
        self.reactor.unwatch_op(conn.recv_op);
        if armed {
            settle_recv(&self.reactor, conn.recv_op);
        }
        for r in self.reactor.take_refs(conn.recv_op) {
            self.reactor.release(r);
        }
    }

    pub(crate) fn take_recv_ready(&mut self, conn: &mut Conn) {
        let mut refs = Vec::new();
        self.reactor.take_refs_into(conn.recv_op, &mut refs);
        conn.cipher.extend(refs);
    }

    pub(crate) fn restore_handoff(&mut self, cid: ConnId, conn: Conn) {
        let pump = !conn.cipher.is_empty();
        self.conns.insert(cid, conn);
        if pump {
            if let Some(conn) = self.conns.get_mut(&cid) {
                conn.needs_pump = true;
            }
            if !self.repump.contains(&cid) {
                self.repump.push(cid);
            }
        }
    }

    /// Adopt a connection queued on this server's channel: allocate fresh arena
    /// slots, submit `Recv` on this reactor, and register it under a new id.
    pub(crate) fn adopt_connection(&mut self, state: HandoffConn) -> io::Result<()> {
        let Some(rx_slot) = self.plain.alloc() else {
            return Err(no_slot());
        };
        let Some(tx_slot) = self.tx.alloc() else {
            self.plain.free(rx_slot);
            return Err(no_slot());
        };
        let fd = state.fd.as_raw_fd();
        let recv_op = match self.reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
            Ok(op) => op,
            Err(error) => {
                self.plain.free(rx_slot);
                self.tx.free(tx_slot);
                return Err(error);
            }
        };
        let id = self.next_id;
        self.next_id += 1;
        let conn = state.into_conn(id, recv_op, rx_slot, tx_slot);
        let adopted_ws = conn.ws.is_some();
        self.recv_index.insert(recv_op, id);
        self.armed_recv.insert(recv_op);
        self.conns.insert(id, conn);
        self.count += 1;
        if adopted_ws {
            self.adopted_ws.push(id);
        }
        Ok(())
    }

    pub(crate) fn forget_pending(&mut self, cid: ConnId) {
        let mut index = 0;
        while index < self.pending.len() {
            if self.pending_conns[index] == cid {
                self.pending.remove(index);
                self.pending_conns.remove(index);
                self.pending_stream.remove(index);
                if index < self.dispatched {
                    self.dispatched -= 1;
                }
            } else {
                index += 1;
            }
        }
    }

    /// The connection ids adopted this tick that arrived already upgraded to
    /// WebSocket, for `server.adopted()` to wrap as `ServerWebSocket`s.
    pub fn take_adopted_ws(&mut self) -> Vec<ConnId> {
        std::mem::take(&mut self.adopted_ws)
    }

    pub(crate) fn drain_adopted(&mut self, report: &mut TickReport) {
        let Some(channel) = self.adopt_channel.clone() else {
            return;
        };
        while let Some(state) = take(&channel) {
            if self.adopt_connection(state).is_err() {
                report.errors += 1;
            }
        }
    }
}

/// Reap a cancelled recv's terminal CQE before its fd moves. Completions for
/// other ops are handed back to the next tick, exactly like a normal drain.
fn settle_recv(reactor: &Reactor, op: OpId) {
    let cancel = reactor.submit(Op::Cancel { target: op }).ok();
    let mut scratch = Vec::new();
    for _ in 0..SETTLE_PASSES {
        scratch.clear();
        reactor.drain(&mut scratch);
        let settled = scratch.iter().any(|c| c.op == op);
        let missing = cancel.is_some_and(|cancel| {
            scratch
                .iter()
                .any(|c| c.op == cancel && c.result == -libc::ENOENT)
        });
        let rest: Vec<_> = scratch
            .drain(..)
            .filter(|c| c.op != op && Some(c.op) != cancel)
            .collect();
        reactor.defer(rest);
        if settled || missing {
            break;
        }
        std::thread::yield_now();
    }
}

pub(crate) fn pass(channel: &str, conn: HandoffConn) -> io::Result<()> {
    if let Ok(mut closed) = closed().lock() {
        closed.remove(channel);
    }
    let mut map = registry().lock().map_err(|_| poisoned())?;
    sweep_expired(&mut map);
    if pinned(&map) >= HANDOFF_TOTAL_CAPACITY {
        return Err(full("all handoff channels"));
    }
    let queue = map.entry(channel.to_owned()).or_default();
    if queue.len() >= HANDOFF_CAPACITY {
        return Err(full(channel));
    }
    queue.push_back(PinnedConn {
        conn,
        deadline: Instant::now() + HANDOFF_TTL,
    });
    Ok(())
}

pub(crate) fn take(channel: &str) -> Option<HandoffConn> {
    let mut map = registry().lock().ok()?;
    sweep_expired(&mut map);
    let conn = map.get_mut(channel).and_then(|queue| queue.pop_front());
    if map.get(channel).is_some_and(|queue| queue.is_empty()) {
        map.remove(channel);
    }
    conn.map(|pinned| pinned.conn)
}

fn registry() -> &'static Mutex<HashMap<String, VecDeque<PinnedConn>>> {
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pinned(map: &HashMap<String, VecDeque<PinnedConn>>) -> usize {
    map.values().map(VecDeque::len).sum()
}

fn sweep_expired(map: &mut HashMap<String, VecDeque<PinnedConn>>) {
    let now = Instant::now();
    map.retain(|_, queue| {
        queue.retain(|pinned| pinned.deadline > now);
        !queue.is_empty()
    });
}

fn full(channel: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt-http: handoff channel {channel:?} is full"),
    )
}

fn closed() -> &'static Mutex<HashSet<String>> {
    CLOSED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Mark `channel` closed: the sending endpoint is gone, so an adopt loop may
/// finish once the queue is empty.
pub(crate) fn mark_closed(channel: &str) {
    if let Ok(mut closed) = closed().lock() {
        closed.insert(channel.to_owned());
    }
    if let Ok(mut map) = registry().lock() {
        map.remove(channel);
    }
}

pub(crate) fn is_closed(channel: &str) -> bool {
    closed()
        .lock()
        .map_or(false, |closed| closed.contains(channel))
}

fn check_handoff(conn: &Conn) -> io::Result<()> {
    if conn.inflight.is_some() {
        return refuse(io::ErrorKind::WouldBlock, "a send is in flight");
    }
    if !conn.cipher.is_empty() || conn.cipher_off != 0 {
        return refuse(io::ErrorKind::WouldBlock, "ciphertext is buffered");
    }

    if conn.tx_len != 0 || conn.pending_out() > 0 {
        return refuse(io::ErrorKind::WouldBlock, "plaintext output is buffered");
    }
    if conn.tls.as_ref().is_some_and(|tls| tls.wants_write()) {
        return refuse(io::ErrorKind::WouldBlock, "rustls has pending records");
    }
    if conn.h2.is_some() {
        return refuse(io::ErrorKind::InvalidInput, "HTTP/2 stream state is live");
    }
    if conn.sse.is_some() {
        return refuse(io::ErrorKind::InvalidInput, "an SSE subscription is live");
    }
    if conn.tunnel.is_some() {
        return refuse(
            io::ErrorKind::InvalidInput,
            "the connection is spliced to an upstream",
        );
    }
    if stream_on_conn(conn.id) {
        return refuse(io::ErrorKind::InvalidInput, "a response stream is live");
    }
    if conn.req_body.is_some() {
        return refuse(io::ErrorKind::InvalidInput, "a request body stream is live");
    }
    if conn.file_send.is_some() {
        return refuse(io::ErrorKind::WouldBlock, "a file body is being sent");
    }
    Ok(())
}

fn refuse(kind: io::ErrorKind, reason: &str) -> io::Result<()> {
    Err(io::Error::new(
        kind,
        format!("rt-http: connection cannot be handed off: {reason}"),
    ))
}

fn unknown_conn(cid: ConnId) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt-http: no connection {cid}"),
    )
}

fn poisoned() -> io::Error {
    io::Error::other("rt-http: handoff registry poisoned")
}

fn no_slot() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "rt-http: no free arena slot to adopt a connection",
    )
}

impl HandoffConn {
    pub(crate) fn from_conn(conn: Conn) -> Self {
        // SAFETY: `conn` owned `fd` and is being consumed; ownership moves into
        // the `OwnedFd`, whose drop closes it if the handoff is refused.
        let fd = unsafe { OwnedFd::from_raw_fd(conn.fd) };
        Self {
            fd,
            peer: conn.peer,
            tls: conn.tls,
            ktls: conn.ktls,
            alpn: conn.alpn,
            ws: conn.ws,
            inbuf: conn.inbuf,
            out: conn.out,
            preface: conn.preface,
            read_closed: conn.read_closed,
            requests: conn.requests,
        }
    }

    fn into_conn(self, id: ConnId, recv_op: OpId, rx_slot: u32, tx_slot: u32) -> Conn {
        let Self {
            fd,
            peer,
            tls,
            ktls,
            alpn,
            ws,
            inbuf,
            out,
            preface,
            read_closed,
            requests,
        } = self;
        Conn {
            id,
            fd: fd.into_raw_fd(),
            peer,
            tls,
            ktls_ready: false,
            ktls_wanted: false,
            ktls_arming: false,
            ktls,
            recv_armed: true,
            rx_mode: super::RxMode::Multishot,
            rx_want: super::RxMode::Multishot,
            rx_switching: false,
            rx_armed_one_shot: false,
            ktls_rx_slot: None,
            ktls_rx_len: 0,
            plain_drained: true,
            recv_op,
            cipher: VecDeque::new(),
            cipher_off: 0,
            rx_slot,
            tx_slot,
            tx_len: 0,
            inflight: None,
            inbuf,
            head_pinned: false,
            needs_pump: false,
            dirty: false,
            queued: false,
            send_stall: None,
            read_closed,
            close_after_flush: false,
            requests,
            sse: None,
            ws,
            alpn,
            h2: None,
            out,
            out_off: 0,
            preface,
            req_body: None,
            tunnel: None,
            file_send: None,
        }
    }
}
