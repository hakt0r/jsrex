use super::*;

/// Move queued cleartext straight into the transmit slot (no encryption).
pub(crate) fn accumulate_plain(tx: &SlotArena, conn: &mut Conn) {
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


pub(crate) fn submit_send(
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
pub(crate) fn pump_file_send(conn: &mut Conn) {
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


pub(crate) fn accept_tls(conn: &mut Conn, bytes: &[u8]) -> io::Result<()> {
    let n = match conn.tls.as_mut() {
        Some(tls) => tls.write(bytes)?,
        None => bytes.len(),
    };
    if n < bytes.len() {
        conn.out.extend_from_slice(&bytes[n..]);
    }
    Ok(())
}


pub(crate) fn retryable_send_error(result: i32) -> bool {
    result == -libc::EAGAIN || result == -libc::ENOBUFS
}


pub(crate) fn resize_scratch(scratch: &mut Vec<u8>, need: usize) {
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
