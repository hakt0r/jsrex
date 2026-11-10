use std::io;

use rustc_hash::FxHashMap;

use rt_net::{Response, ServerSentEvent};
use rt_ring::{FdRef, Op, OpId, Reactor};

use rt_http_common::arena::SlotArena;
use rt_http_common::tls::CipherOut;

use super::note_output;
use super::{Conn, ConnId, Inflight, Server, TickReport};

/// The most plaintext one streaming response may queue in one tick. Small enough
/// that a slow peer leaves at most this much per stream in flight, yet far above
/// an HTTP/2 frame, so normal chunks send in one piece.
pub(crate) const STREAM_CHUNK: usize = 64 * 1024;

/// How long a send may make no progress before the connection is treated as
/// dead. Backpressure is retried on later ticks, never in a tight ring loop.
const SEND_STALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Plaintext bytes kept resident between responses. Larger one-off buffers are
/// released so a single big response cannot set the server's floor forever.
const SCRATCH_RETAIN: usize = 16 * 1024;

/// The most file bytes one `sendfile` call moves. The pump loops until the
/// socket backpressures, so this only bounds a single syscall, not the response.
const FILE_CHUNK: usize = 1024 * 1024;

/// The most file bytes one connection may push in one flush. The socket buffer
/// usually stops the loop far earlier; this only defends against a kernel that
/// accepts writes without bound.
const FILE_BUDGET: usize = 8 * 1024 * 1024;

impl Server {
    /// Serialize `resp` into the server scratch buffer and queue its plaintext
    /// for encryption. The scratch copy is producer-owned response bytes (the
    /// documented exception); rustls encrypts it into records.
    pub(crate) fn enqueue_response(&mut self, conn: &mut Conn, resp: &Response) -> io::Result<()> {
        let need = resp.encoded_len();
        if stage_direct(&self.tx, conn, need) {
            let room = &mut self.tx.slot_mut(conn.tx_slot)[conn.tx_len..];
            conn.tx_len += resp.write_to(room);
            conn.dirty = true;
            self.mark_output(conn);
            return Ok(());
        }
        resize_scratch(&mut self.scratch, need);
        let written = resp.write_to(&mut self.scratch);
        self.scratch.truncate(written);
        write_plaintext(conn, &self.scratch)?;
        self.mark_output(conn);
        Ok(())
    }

    /// Serialize with `fill` into the transmit slot (kTLS) or the scratch
    /// buffer, without an intermediate `Response`. `need` must be exact: the
    /// direct lane sizes the slot to the bytes `fill` writes.
    pub(crate) fn enqueue_prepared<F>(
        &mut self,
        conn: &mut Conn,
        need: usize,
        fill: F,
    ) -> io::Result<()>
    where
        F: FnOnce(&mut [u8]) -> usize,
    {
        if stage_direct(&self.tx, conn, need) {
            let room = &mut self.tx.slot_mut(conn.tx_slot)[conn.tx_len..][..need];
            conn.tx_len += fill(room);
            conn.dirty = true;
            self.mark_output(conn);
            return Ok(());
        }
        resize_scratch(&mut self.scratch, need);
        let written = fill(&mut self.scratch[..need]);
        self.scratch.truncate(written);
        write_plaintext(conn, &self.scratch)?;
        self.mark_output(conn);
        Ok(())
    }

    /// Queue a streaming response head: a normal HTTP/1.1 head with
    /// `transfer-encoding: chunked` and no `content-length`.
    pub(crate) fn enqueue_stream_head(
        &mut self,
        conn: &mut Conn,
        status: u16,
        headers: &[(String, String)],
        keep_alive: bool,
    ) -> io::Result<()> {
        let mut response = Response::new(status);
        for (name, value) in headers {
            response.header(name.clone(), value.clone());
        }
        response.headers_mut().remove("content-length");
        response.header("transfer-encoding", "chunked");
        response.set_keep_alive(keep_alive);
        self.enqueue_response(conn, &response)
    }

    /// Queue one chunk of a streaming response body. `end` appends the terminal
    /// zero-length chunk.
    pub(crate) fn enqueue_stream_chunk(
        &mut self,
        conn: &mut Conn,
        data: &[u8],
        end: bool,
    ) -> io::Result<()> {
        self.scratch.clear();
        if !data.is_empty() {
            let prefix = format!("{:x}\r\n", data.len());
            self.scratch.extend_from_slice(prefix.as_bytes());
            self.scratch.extend_from_slice(data);
            self.scratch.extend_from_slice(b"\r\n");
        }
        if end {
            self.scratch.extend_from_slice(b"0\r\n\r\n");
        }
        let bytes = std::mem::take(&mut self.scratch);
        let result = if stage_direct(&self.tx, conn, bytes.len()) {
            self.tx.write_at(conn.tx_slot, conn.tx_len, &bytes);
            conn.tx_len += bytes.len();
            conn.dirty = true;
            Ok(())
        } else {
            write_plaintext(conn, &bytes)
        };
        self.scratch = bytes;
        self.scratch.clear();
        trim_scratch(&mut self.scratch, SCRATCH_RETAIN);
        if result.is_ok() {
            self.mark_output(conn);
        }
        result
    }

    /// How many plaintext bytes may be queued for an HTTP/1.1 stream now. A send
    /// already in flight means the socket is the bottleneck: report no credit.
    pub(crate) fn stream_h1_credit(conn: &Conn) -> usize {
        if conn.inflight.is_some() {
            return 0;
        }
        STREAM_CHUNK.saturating_sub(conn.pending_out().min(STREAM_CHUNK))
    }

    /// Serialize an SSE frame and queue it for encryption.
    pub(crate) fn enqueue_frame(
        &mut self,
        conn: &mut Conn,
        ev: &ServerSentEvent,
    ) -> io::Result<()> {
        let need = ev.encoded_len();
        resize_scratch(&mut self.scratch, need);
        let written = ev.write_to(&mut self.scratch);
        self.scratch.truncate(written);
        if stage_direct(&self.tx, conn, self.scratch.len()) {
            self.tx.write_at(conn.tx_slot, conn.tx_len, &self.scratch);
            conn.tx_len += self.scratch.len();
            conn.dirty = true;
        } else {
            write_plaintext(conn, &self.scratch)?;
        }
        self.mark_output(conn);
        Ok(())
    }

    /// Flush every connection with queued output, in the order it was marked.
    /// A failure is contained to its connection: it is closed and the rest of
    /// the queue still flushes. One poisoned transport must never mute the
    /// whole listener.
    pub(crate) fn flush_all_tls(&mut self, report: &mut TickReport) {
        let mut failed = Vec::new();
        {
            let Server {
                conns,
                tx,
                reactor,
                send_index,
                flushq,
                flushq_next,
                ..
            } = self;
            let mut ids = std::mem::take(flushq);
            let mut next = std::mem::take(flushq_next);
            next.clear();
            for cid in ids.drain(..) {
                let Some(conn) = conns.get_mut(&cid) else {
                    continue;
                };
                conn.queued = false;
                if !conn.dirty {
                    continue;
                }
                if conn.inflight.is_some() {
                    conn.queued = true;
                    next.push(cid);
                    continue;
                }
                if flush_conn_tls(tx, reactor, send_index, conn).is_err() {
                    conn.dirty = false;
                    failed.push(cid);
                    continue;
                }
                if conn.dirty {
                    conn.queued = true;
                    next.push(cid);
                }
            }
            *flushq = next;
            *flushq_next = ids;
        }
        for cid in failed {
            self.fail_conn(cid, report);
        }
    }

    /// Flush pending output outside the tick (stream pulls, request acks).
    /// Per-connection failures are contained instead of aborting the caller.
    pub(crate) fn flush_now(&mut self) {
        let mut report = TickReport::default();
        self.flush_h2_output(&mut report);
        self.flush_all_tls(&mut report);
    }

    /// HTTP/2-only flush for an acknowledgement or reset.
    pub(crate) fn flush_h2_now(&mut self) {
        let mut report = TickReport::default();
        self.flush_h2_output(&mut report);
    }

    /// Flush one connection's queued output (no scan of the other connections).
    pub(crate) fn flush_conn(&mut self, cid: ConnId) -> io::Result<()> {
        let Server {
            conns,
            tx,
            reactor,
            send_index,
            flushq,
            ..
        } = self;
        let Some(conn) = conns.get_mut(&cid) else {
            return Ok(());
        };
        if conn.inflight.is_some() {
            if conn.dirty {
                note_output(flushq, conn);
            }
            return Ok(());
        }
        flush_conn_tls(tx, reactor, send_index, conn)?;
        if conn.dirty {
            note_output(flushq, conn);
        }
        Ok(())
    }
}

/// A kTLS response can be laid straight into the transmit slot: the kernel
/// encrypts in place, so the `out` queue and its extra copy are unnecessary.
fn stage_direct(tx: &SlotArena, conn: &Conn, len: usize) -> bool {
    conn.ktls
        && conn.inflight.is_none()
        && conn.pending_out() == 0
        && len <= tx.slot_size() - conn.tx_len
}

fn flush_conn_tls(
    tx: &SlotArena,
    reactor: &Reactor,
    send_index: &mut FxHashMap<OpId, ConnId>,
    conn: &mut Conn,
) -> io::Result<()> {
    if conn.inflight.is_some() || !conn.dirty {
        return Ok(());
    }
    if conn.tls.is_some() {
        encrypt_pending(tx, conn)?;
    } else {
        accumulate_plain(tx, conn);
    }
    if conn.tx_len > 0 {
        submit_send(tx, reactor, send_index, conn)?;
    } else {
        pump_file_send(conn);
    }
    conn.dirty = still_dirty(conn);
    Ok(())
}

/// Whether this connection's TLS layer has raised a fatal error. The driver
/// owns that state; the server only reacts to it — discard plaintext and let the
/// lifecycle (`close_after_flush`) retire the connection.
pub(crate) fn tls_failed(conn: &Conn) -> bool {
    conn.tls.as_ref().is_some_and(|tls| tls.is_failed())
}

/// Encrypt pending plaintext (TLS path): drain rustls's queued records, offer
/// it the tail the buffer limit rejected, then drain the records that produced.
/// A failed connection has one record left — its fatal alert — which the first
/// pass drains; its plaintext can never be sent and is dropped.
fn encrypt_pending(tx: &SlotArena, conn: &mut Conn) -> io::Result<()> {
    if tls_failed(conn) {
        drop_pending(conn);
        return accumulate_tls(tx, conn);
    }
    accumulate_tls(tx, conn)?;
    drain_tls_backlog(conn)?;
    accumulate_tls(tx, conn)
}

fn drop_pending(conn: &mut Conn) {
    let n = conn.pending_out();
    conn.consume_out(n);
}

fn drain_tls_backlog(conn: &mut Conn) -> io::Result<()> {
    if tls_failed(conn) || conn.pending_out() == 0 {
        return Ok(());
    }
    let written = match conn.tls.as_mut() {
        Some(tls) => tls.write(&conn.out[conn.out_off..])?,
        None => return Ok(()),
    };
    conn.consume_out(written);
    Ok(())
}

/// Whether bytes remain for a later flush: rustls records not yet copied into
/// the transmit slot, plaintext rustls has not accepted yet, or cleartext not
/// yet moved into the slot.
fn still_dirty(conn: &Conn) -> bool {
    conn.pending_out() > 0
        || conn.file_send.is_some()
        || conn.tls.as_ref().is_some_and(|tls| tls.wants_write())
}

/// Encrypt pending plaintext into the transmit slot (TLS path). A failed
/// connection still runs this: its queued fatal alert is the only output left.
fn accumulate_tls(tx: &SlotArena, conn: &mut Conn) -> io::Result<()> {
    let Some(tls) = conn.tls.as_mut() else {
        return Ok(());
    };
    loop {
        if !tls.wants_write() || conn.tx_len >= tx.slot_size() {
            break;
        }
        let mut out = CipherOut::new(tx, conn.tx_slot, conn.tx_len);
        match tls.write_tls(&mut out) {
            Ok(n) => {
                conn.tx_len = out.offset;
                if n == 0 {
                    break;
                }
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                conn.tx_len = out.offset;
                break;
            }
            Err(e) => {
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Move queued cleartext straight into the transmit slot (no encryption).
fn accumulate_plain(tx: &SlotArena, conn: &mut Conn) {
    let room = tx.slot_size().saturating_sub(conn.tx_len);
    let n = room.min(conn.pending_out());
    if n == 0 {
        return;
    }
    let off = conn.out_off;
    tx.write_at(conn.tx_slot, conn.tx_len, &conn.out[off..off + n]);
    conn.tx_len += n;
    conn.consume_out(n);
}

fn submit_send(
    tx: &SlotArena,
    reactor: &Reactor,
    send_index: &mut FxHashMap<OpId, ConnId>,
    conn: &mut Conn,
) -> io::Result<()> {
    let buf = tx.buf_ref(conn.tx_slot, 0, conn.tx_len);
    let op = reactor.submit_batched(Op::Send {
        fd: FdRef::raw(conn.fd),
        buf,
    })?;
    conn.inflight = Some(Inflight {
        op,
        total: conn.tx_len as u32,
        sent: 0,
    });
    send_index.insert(op, conn.id);
    Ok(())
}

/// Record a `Send` completion. A short write re-submits the remainder of the
/// slot; a full write clears the slot so the next flush can fill it again.
pub(crate) fn finish_send(
    conns: &mut FxHashMap<ConnId, Conn>,
    tx: &SlotArena,
    reactor: &Reactor,
    send_index: &mut FxHashMap<OpId, ConnId>,
    flushq: &mut Vec<ConnId>,
    cid: ConnId,
    op: OpId,
    result: i32,
    report: &mut TickReport,
) {
    send_index.remove(&op);
    let Some(conn) = conns.get_mut(&cid) else {
        return;
    };
    let Some(inf) = conn.inflight.take() else {
        return;
    };
    if inf.op != op {
        conn.inflight = Some(inf);
        return;
    }
    if result <= 0 {
        if !retryable_send_error(result) {
            conn.close_after_flush = true;
            conn.tx_len = 0;
            report.errors += 1;
            return;
        }
        // Backpressure. Retrying immediately would spin the reactor: the
        // completion for a still-full socket is ready again right away. Keep
        // the slot, requeue the connection and try on a later tick; a peer that
        // never drains is closed once the stall deadline passes.
        let now = std::time::Instant::now();
        let stalled_since = *conn.send_stall.get_or_insert(now);
        if now.saturating_duration_since(stalled_since) >= SEND_STALL_LIMIT {
            conn.close_after_flush = true;
            conn.tx_len = 0;
            report.errors += 1;
            return;
        }
        note_output(flushq, conn);
        return;
    }
    let sent = inf.sent + result as u32;
    conn.send_stall = None;
    if sent < inf.total {
        let buf = tx.buf_ref(conn.tx_slot, sent as usize, (inf.total - sent) as usize);
        match reactor.submit_batched(Op::Send {
            fd: FdRef::raw(conn.fd),
            buf,
        }) {
            Ok(newop) => {
                conn.inflight = Some(Inflight {
                    op: newop,
                    sent,
                    ..inf
                });
                send_index.insert(newop, cid);
            }
            Err(_) => {
                conn.close_after_flush = true;
                conn.tx_len = 0;
                report.errors += 1;
            }
        }
    } else {
        conn.tx_len = 0;
        pump_file_send(conn);
        conn.dirty = still_dirty(conn);
        if conn.dirty {
            note_output(flushq, conn);
        }
    }
}

/// Push the next slice of a file response straight from the page cache into the
/// socket. On a kTLS connection the kernel encrypts those pages, so the body is
/// never mapped or copied through user space.
fn pump_file_send(conn: &mut Conn) {
    let Some(mut file) = conn.file_send.take() else {
        return;
    };
    if !conn.ktls {
        // `sendfile` writes plaintext: the kernel may only be handed a file body
        // once it owns the record layer.
        conn.close_after_flush = true;
        return;
    }
    let fd = conn.fd;
    let mut budget = FILE_BUDGET;
    loop {
        let want = file.remaining().min(FILE_CHUNK).min(budget);
        if want == 0 {
            break;
        }
        // SAFETY: `fd` is this connection's live socket and `file.fd()` its live
        // read-only file; the kernel advances `offset` by the bytes it accepted.
        let n = unsafe { libc::sendfile(fd, file.fd(), &mut file.offset, want) };
        if n > 0 {
            file.sent += n as usize;
            budget -= n as usize;
            conn.send_stall = None;
            conn.dirty = true;
            continue;
        }
        if n == 0 {
            conn.close_after_flush = true;
            return;
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock || err.raw_os_error() == Some(libc::ENOBUFS) {
            let now = std::time::Instant::now();
            let since = *conn.send_stall.get_or_insert(now);
            if now.saturating_duration_since(since) >= SEND_STALL_LIMIT {
                conn.close_after_flush = true;
                return;
            }
            conn.dirty = true;
            break;
        }
        conn.close_after_flush = true;
        return;
    }
    if file.remaining() > 0 {
        conn.file_send = Some(file);
    }
}

/// Queue `bytes` as plaintext for the transport. rustls may reject a tail at
/// its buffer limit; that tail is retained in `out` and retried in order.
/// On the cleartext path the bytes wait in `out` until a flush.
pub(crate) fn write_plaintext(conn: &mut Conn, bytes: &[u8]) -> io::Result<()> {
    if tls_failed(conn) {
        return Ok(());
    }
    conn.dirty = true;
    if conn.tls.is_none() || conn.pending_out() > 0 {
        conn.out.extend_from_slice(bytes);
        return Ok(());
    }
    accept_tls(conn, bytes)
}

fn accept_tls(conn: &mut Conn, bytes: &[u8]) -> io::Result<()> {
    let n = match conn.tls.as_mut() {
        Some(tls) => tls.write(bytes)?,
        None => bytes.len(),
    };
    if n < bytes.len() {
        conn.out.extend_from_slice(&bytes[n..]);
    }
    Ok(())
}

fn retryable_send_error(result: i32) -> bool {
    result == -libc::EAGAIN || result == -libc::ENOBUFS
}

fn resize_scratch(scratch: &mut Vec<u8>, need: usize) {
    scratch.clear();
    if scratch.capacity() < need {
        scratch.reserve(need);
    }
    scratch.resize(need, 0);
    trim_scratch(scratch, SCRATCH_RETAIN);
}

pub(crate) fn trim_scratch(scratch: &mut Vec<u8>, retain: usize) {
    if scratch.capacity() > retain.max(scratch.len()) {
        scratch.shrink_to(retain);
    }
}
