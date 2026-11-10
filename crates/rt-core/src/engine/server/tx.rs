use super::*;
use std::io;
use std::os::fd::AsRawFd;

use rt_ring::{BufRef, FdRef, Op, OpId};

use super::super::wire::{head_has, put, put_uint};
use super::NetServer;

impl NetServer {
    /// Body bytes a streaming response may queue on `cid` right now: the
    /// transmit window minus what the socket has not accepted yet. Zero means
    /// JS must keep its chunk until a send completion reopens the window.
    pub(crate) fn stream_credit(&self, cid: u64) -> usize {
        let Some(conn) = self.cget(cid) else {
            return 0;
        };
        STREAM_WINDOW.saturating_sub(conn.queued_bytes())
    }

    pub(crate) fn alloc_tx(&mut self) -> Option<u32> {
        self.tx_free.pop()
    }

    pub(crate) fn free_tx(&mut self, slot: u32) {
        self.tx_free.push(slot);
    }

    /// A mutable view of `len` bytes at `within` into transmit `slot`. The slot
    /// is exclusively owned by the caller (removed from the free list) and not
    /// in flight, so the borrow is unique.
    pub(crate) fn write_slot(
        &self,
        slot: u32,
        within: usize,
        f: impl FnOnce(&mut [u8]) -> usize,
    ) -> usize {
        let base = self.reactor.arena_ptr(self.tx_arena) as *mut u8;
        let offset = slot as usize * self.tx_slot + within;
        let len = self.tx_slot - within;
        // SAFETY: `offset..offset+len` is within the transmit arena, which lives
        // until the reactor drops; the slot is exclusively ours here.
        let slice = unsafe { std::slice::from_raw_parts_mut(base.add(offset), len) };
        f(slice)
    }

    /// Append `parts` to `conn`'s open transmit slot, packing consecutive parts
    /// and consecutive responses into it until it fills. A small head and its
    /// inline body — and every pipelined response queued in the same tick —
    /// therefore land in **one** segment (one `send`) until the slot fills.
    pub(crate) fn push_parts(&mut self, conn: &mut ConnState, parts: &[&[u8]]) -> io::Result<()> {
        for part in parts {
            let mut off = 0usize;
            while off < part.len() {
                let (slot, used) = match conn.open_tx {
                    Some(ref o) => (o.slot, o.used),
                    None => {
                        let s = self.alloc_tx().ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::WouldBlock,
                                "rt:net: transmit arena exhausted",
                            )
                        })?;
                        conn.open_tx = Some(OpenTx { slot: s, used: 0 });
                        (s, 0)
                    }
                };
                let n = (self.tx_slot - used as usize).min(part.len() - off);
                self.write_slot(slot, used as usize, |dst| {
                    dst[..n].copy_from_slice(&part[off..off + n]);
                    n
                });
                off += n;
                if let Some(ref mut o) = conn.open_tx {
                    o.used += n as u32;
                }
                let filled = conn
                    .open_tx
                    .as_ref()
                    .map_or(false, |o| o.used as usize == self.tx_slot);
                if filled {
                    self.close_open_tx(conn);
                }
            }
        }
        Ok(())
    }

    /// Emit the connection's open transmit slot as one segment, so its bytes go
    /// out in order ahead of whatever is queued next. A no-op when nothing is
    /// buffered.
    pub(crate) fn close_open_tx(&mut self, conn: &mut ConnState) {
        if let Some(o) = conn.open_tx.take() {
            if o.used > 0 {
                conn.segments.push_back(Segment::Tx {
                    slot: o.slot,
                    offset: 0,
                    len: o.used,
                });
            } else {
                self.free_tx(o.slot);
            }
        }
    }

    /// Build the response head (status line + JS headers + `content-length` /
    /// `content-type` / `connection` when absent) into `out_scratch`, then queue
    /// it — with an optional inline body — as **one** transmit segment, so a
    /// response leaves in a single `send` instead of a head/body pair one tick
    /// apart. Zero-copy bodies are queued separately by the caller.
    pub(crate) fn queue_head(
        &mut self,
        conn: &mut ConnState,
        status: u16,
        head: &[u8],
        content_length: Option<u64>,
        content_type: Option<&str>,
        keep_alive: bool,
        inline_body: Option<&[u8]>,
    ) -> io::Result<()> {
        let reason = rt_net::reason_phrase(status);
        let has_cl = head_has(head, b"content-length")
            || head_has(head, b"transfer-encoding")
            || content_length.is_none();
        let has_ct = content_type.is_none() || head_has(head, b"content-type");
        let has_conn = head_has(head, b"connection");
        let mut h = std::mem::take(&mut self.out_scratch);
        h.clear();
        let mut pos = 0usize;
        h.resize(64 + head.len() + 64, 0);
        put(&mut h, &mut pos, b"HTTP/1.1 ");
        put_uint(&mut h, &mut pos, status as u64);
        put(&mut h, &mut pos, b" ");
        put(&mut h, &mut pos, reason.as_bytes());
        put(&mut h, &mut pos, b"\r\n");
        put(&mut h, &mut pos, head);
        if let Some(len) = content_length {
            if !has_cl {
                put(&mut h, &mut pos, b"content-length: ");
                put_uint(&mut h, &mut pos, len);
                put(&mut h, &mut pos, b"\r\n");
            }
        }
        if !has_ct {
            if let Some(ct) = content_type {
                put(&mut h, &mut pos, b"content-type: ");
                put(&mut h, &mut pos, ct.as_bytes());
                put(&mut h, &mut pos, b"\r\n");
            }
        }
        if !has_conn {
            put(
                &mut h,
                &mut pos,
                if keep_alive {
                    b"connection: keep-alive\r\n".as_slice()
                } else {
                    b"connection: close\r\n".as_slice()
                },
            );
        }
        put(&mut h, &mut pos, b"\r\n");
        h.truncate(pos);
        let result = match inline_body {
            Some(body) => self.push_parts(conn, &[&h, body]),
            None => self.push_parts(conn, &[&h]),
        };
        self.out_scratch = h;
        result
    }

    /// Queue a zero-copy body read straight from an external arena.
    pub(crate) fn queue_ext_body(
        &mut self,
        conn: &mut ConnState,
        arena: u32,
        offset: u32,
        len: u32,
    ) {
        self.close_open_tx(conn);
        conn.segments.push_back(Segment::Ext {
            arena,
            offset,
            len,
            cleanup: None,
        });
    }

    /// Submit **every** segment queued for `conn` now, in order. The socket
    /// preserves submission order, so a response's head and body leave in the
    /// same tick; a pipelined batch no longer costs one segment per tick. Stops
    /// at the first submit failure (the connection is then closed once its
    /// submitted output drains).
    pub(crate) fn flush_conn(&mut self, cid: u64) {
        let Some(mut conn) = self.ctake(cid) else {
            return;
        };
        self.pump_tx(&mut conn);
        self.cput(cid, conn);
    }

    fn pump_tx(&mut self, conn: &mut ConnState) {
        self.close_open_tx(conn);
        while let Some(seg) = conn.segments.pop_front() {
            match self.submit_segment(conn, seg) {
                Ok(inf) => conn.inflight.push_back(inf),
                Err(_) => {
                    // `submit_segment` released `seg` on failure.
                    conn.close_after_flush = true;
                    break;
                }
            }
        }
    }

    fn submit_segment(&mut self, conn: &mut ConnState, seg: Segment) -> io::Result<Inflight> {
        let fd = FdRef::raw(conn.socket.as_raw_fd());
        match seg {
            Segment::Tx { slot, offset, len } => {
                let buf = BufRef {
                    arena: self.tx_arena,
                    offset: slot * self.tx_slot as u32 + offset,
                    len,
                };
                match self.reactor.submit_batched(Op::Send { fd, buf }) {
                    Ok(op) => {
                        self.send_index.insert(op, conn.id);
                        Ok(Inflight {
                            op,
                            kind: SegKind::Tx { slot },
                            cleanup: None,
                            sent: 0,
                            total: len,
                        })
                    }
                    Err(e) => {
                        self.free_tx(slot);
                        Err(e)
                    }
                }
            }
            Segment::Ext {
                arena,
                offset,
                len,
                cleanup,
            } => {
                let buf = BufRef { arena, offset, len };
                match self.reactor.submit_batched(Op::Send { fd, buf }) {
                    Ok(op) => {
                        self.send_index.insert(op, conn.id);
                        Ok(Inflight {
                            op,
                            kind: SegKind::Ext { arena, offset },
                            cleanup,
                            sent: 0,
                            total: len,
                        })
                    }
                    Err(e) => {
                        self.release_ext(arena, cleanup);
                        Err(e)
                    }
                }
            }
        }
    }

    /// Release a queued (never-submitted) segment's resources.
    pub(crate) fn release_segment(&mut self, seg: Segment) {
        match seg {
            Segment::Tx { slot, .. } => self.free_tx(slot),
            Segment::Ext { arena, cleanup, .. } => self.release_ext(arena, cleanup),
        }
    }

    /// Release a completed in-flight segment's resources.
    pub(crate) fn release_inflight(&mut self, inf: Inflight) {
        match inf.kind {
            SegKind::Tx { slot } => self.free_tx(slot),
            SegKind::Ext { arena, .. } => self.release_ext(arena, inf.cleanup),
        }
    }

    pub(crate) fn release_ext(&mut self, arena: u32, cleanup: Option<ExtCleanup>) {
        self.reactor.unregister_external(arena);
        if let Some(c) = cleanup {
            // SAFETY: the mapping was created by `queue_file_body` and the fd is
            // owned here; the send that read it has completed.
            unsafe {
                libc::munmap(c.ptr as *mut libc::c_void, c.len);
                libc::close(c.fd);
            }
        }
        self.released_ext.push(arena);
    }

    /// Complete the `result` of a submitted `Send`. Sends on one socket are
    /// located by op id (their completions need not be delivered in order); a
    /// short write resubmits the remainder in place, and a finished segment
    /// releases and pumps the next queued one — all within this tick.
    pub(crate) fn finish_send(&mut self, cid: u64, op: OpId, result: i32) {
        self.send_index.remove(&op);
        let Some(mut conn) = self.ctake(cid) else {
            return;
        };
        let Some(pos) = conn.inflight.iter().position(|inf| inf.op == op) else {
            self.cput(cid, conn);
            return;
        };
        let mut inf = conn.inflight.remove(pos).expect("position just found");
        if result <= 0 {
            self.release_inflight(inf);
            conn.close_after_flush = true;
            self.cput(cid, conn);
            return;
        }
        let sent = inf.sent + result as u32;
        if sent < inf.total {
            // Short write: resubmit the remainder of the same segment.
            let fd = FdRef::raw(conn.socket.as_raw_fd());
            let (arena, offset) = match inf.kind {
                SegKind::Tx { slot } => (self.tx_arena, slot * self.tx_slot as u32 + sent),
                SegKind::Ext { arena, offset } => (arena, offset + sent),
            };
            let buf = BufRef {
                arena,
                offset,
                len: inf.total - sent,
            };
            match self.reactor.submit_batched(Op::Send { fd, buf }) {
                Ok(newop) => {
                    self.send_index.insert(newop, cid);
                    inf.op = newop;
                    inf.sent = sent;
                    conn.inflight.push_back(inf);
                }
                Err(_) => {
                    self.release_inflight(inf);
                    conn.close_after_flush = true;
                }
            }
            self.cput(cid, conn);
            return;
        }
        // Whole segment sent: release it and submit whatever is queued next.
        self.release_inflight(inf);
        self.pump_tx(&mut conn);
        let drained = conn.inflight.is_empty() && conn.segments.is_empty();
        let close = conn.close_after_flush && drained;
        self.cput(cid, conn);
        if close {
            self.close_conn(cid);
        }
    }

    /// Serialize a full response (head + inline body) as one coalesced segment.
    pub(crate) fn enqueue_wire(
        &mut self,
        conn: &mut ConnState,
        status: u16,
        head: &[u8],
        body: &[u8],
        keep_alive: bool,
    ) {
        if self
            .queue_head(
                conn,
                status,
                head,
                Some(body.len() as u64),
                None,
                keep_alive,
                Some(body),
            )
            .is_err()
        {
            conn.close_after_flush = true;
            return;
        }
        self.dirty.push(conn.id);
    }

    /// Serialize a zero-copy response: head as a tx segment, body as an external
    /// (or file) segment. Both are queued and submitted in the same tick.
    pub(crate) fn enqueue_zerocopy(
        &mut self,
        conn: &mut ConnState,
        status: u16,
        head: &[u8],
        content_length: Option<u64>,
        content_type: Option<&str>,
        keep_alive: bool,
        body: BodyPlan,
    ) {
        if self
            .queue_head(
                conn,
                status,
                head,
                content_length,
                content_type,
                keep_alive,
                None,
            )
            .is_err()
        {
            if let BodyPlan::Ext { arena, .. } = &body {
                self.release_ext(*arena, None);
            }
            conn.close_after_flush = true;
            return;
        }
        match body {
            BodyPlan::Ext { arena, offset, len } => {
                self.queue_ext_body(conn, arena, offset, len);
            }
            BodyPlan::File { path } => {
                if !self.queue_file_body(conn, &path) {
                    conn.close_after_flush = true;
                    return;
                }
            }
            BodyPlan::None => {}
        }
        self.dirty.push(conn.id);
    }
}
