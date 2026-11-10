use std::io;
use std::sync::Arc;

use rt_ring::ArenaId;

use super::stream::{parse_head, stage_h1, RequestHead};
use super::types::{BodyLease, BodySource, StagedRequest};
use super::{Conn, Server, TickReport};

/// The largest request head (start line plus headers) buffered across reads.
const MAX_HEAD: usize = 64 * 1024;

impl Server {
    /// Parse requests directly out of the plaintext arena slot rustls decrypted
    /// into (`httparse` borrows it — no copy) and stage them. A body that is not
    /// complete in the current buffer is dispatched as a stream and decoded as
    /// more bytes arrive.
    pub(crate) fn consume_plaintext(
        &mut self,
        conn: &mut Conn,
        arena: ArenaId,
        base: usize,
        len: usize,
        report: &mut TickReport,
    ) -> io::Result<()> {
        let (arena, base) = self.plain.locate(arena, base);
        // The receive arena is not ours to borrow: resolve its stable base and
        // read through it, so no `Arc<Reactor>` clone and no reactor lock is
        // taken on the per-request parse path.
        let Some(ptr) = self.arena_bases().base_of(arena) else {
            return Ok(());
        };
        // SAFETY: the arena allocation lives until the reactor drops, which
        // `self` keeps alive; the receive slot is in flight, so only the kernel
        // writes it, and it is not handed back until after this call.
        let bytes = unsafe { std::slice::from_raw_parts((ptr as *const u8).add(base), len) };

        if let Some(body) = conn.req_body.as_ref() {
            let id = body.id();
            if conn.inbuf.is_empty() {
                // The common case: the whole body slice is contiguous in the arena,
                // so decode it in place and only stash the overflow.
                self.feed_h1_body_direct(conn, id, bytes, report)?;
            } else {
                conn.inbuf.extend_from_slice(bytes);
                self.feed_h1_body(conn, id, report)?;
            }
            if conn.req_body.is_some() {
                return Ok(());
            }
            return self.consume_buffered(conn, report);
        }
        if !conn.inbuf.is_empty() {
            if !buffer_head(conn, bytes) {
                self.reject(conn, report);
                return Ok(());
            }
            return self.consume_buffered(conn, report);
        }
        self.consume_zero_copy(conn, arena, base, bytes, report)
    }

    pub(crate) fn arena_bases(&self) -> rt_http_common::arena::ArenaBases<'_> {
        rt_http_common::arena::ArenaBases::new(
            &self.plain,
            self.ktls_rx.as_ref(),
            self.recv_arena,
            self.recv_base,
        )
    }

    fn consume_zero_copy(
        &mut self,
        conn: &mut Conn,
        arena: ArenaId,
        base_off: usize,
        bytes: &[u8],
        report: &mut TickReport,
    ) -> io::Result<()> {
        let mut cursor = bytes;
        loop {
            if cursor.is_empty() {
                break;
            }
            match rt_net::parse_request(cursor) {
                Ok(Some((req, used))) => {
                    let head_off = cursor.as_ptr() as usize - bytes.as_ptr() as usize;
                    let body_len = req
                        .body_ref()
                        .map(|b| b.len())
                        .unwrap_or_else(|| req.body().len());
                    let head_len = used.saturating_sub(body_len);
                    let keep = self.stage_buffered(
                        conn, arena, base_off, req, bytes, head_off, head_len, report,
                    );
                    cursor = &cursor[used..];
                    if !keep {
                        break;
                    }
                }
                Ok(None) => {
                    match parse_head(cursor) {
                        Ok(Some(head)) if has_stream_body(&head) => {
                            let head_off = cursor.as_ptr() as usize - bytes.as_ptr() as usize;
                            let head_len = head.head_len;
                            let body = &cursor[head_len..];
                            let raw = RawHead {
                                arena,
                                base_off,
                                head_off,
                                head_len,
                                base: bytes,
                            };
                            let id = stage_h1(self, conn, head, Some(raw), report);
                            conn.inbuf.extend_from_slice(body);
                            self.feed_h1_body(conn, id, report)?;
                        }
                        Ok(Some(_)) => {
                            if !buffer_head(conn, cursor) {
                                self.reject(conn, report);
                            }
                        }
                        Ok(None) => {
                            if !buffer_head(conn, cursor) {
                                self.reject(conn, report);
                            }
                        }
                        Err(_) => self.reject(conn, report),
                    }
                    break;
                }
                Err(_) => {
                    self.reject(conn, report);
                    break;
                }
            }
        }
        Ok(())
    }

    fn consume_buffered(&mut self, conn: &mut Conn, report: &mut TickReport) -> io::Result<()> {
        loop {
            if let Some(mut body) = conn.req_body.take() {
                let id = body.id();
                match self.feed_into_stream(id, &mut body, &conn.inbuf) {
                    Ok((used, done)) => {
                        conn.inbuf.drain(..used);
                        if !done {
                            conn.req_body = Some(body);
                            break;
                        }
                    }
                    Err(_) => {
                        self.reject(conn, report);
                        return Ok(());
                    }
                }
                continue;
            }
            if conn.inbuf.is_empty() {
                break;
            }
            match rt_net::parse_request(&conn.inbuf) {
                Ok(Some((req, used))) => {
                    let body = if req.body().is_empty() {
                        BodySource::Empty
                    } else {
                        BodySource::Owned(req.body().to_vec())
                    };
                    let keep = req.keep_alive();
                    let staged = staged(conn, req, body, None, None);
                    conn.inbuf.drain(..used);
                    conn.requests += 1;
                    report.requests += 1;
                    self.pending.push(staged);
                    self.pending_conns.push(conn.id);
                    self.pending_stream.push(None);
                    if !keep {
                        break;
                    }
                }
                Ok(None) => match parse_head(&conn.inbuf) {
                    Ok(Some(head)) if has_stream_body(&head) => {
                        conn.inbuf.drain(..head.head_len);
                        stage_h1(self, conn, head, None, report);
                    }
                    Ok(_) if conn.inbuf.len() > MAX_HEAD => {
                        conn.inbuf.clear();
                        self.reject(conn, report);
                        break;
                    }
                    Ok(_) => break,
                    Err(_) => {
                        conn.inbuf.clear();
                        self.reject(conn, report);
                        break;
                    }
                },
                Err(_) => {
                    conn.inbuf.clear();
                    self.reject(conn, report);
                    break;
                }
            }
        }
        Ok(())
    }

    fn feed_h1_body_direct(
        &mut self,
        conn: &mut Conn,
        id: u32,
        bytes: &[u8],
        report: &mut TickReport,
    ) -> io::Result<()> {
        let Some(mut body) = conn.req_body.take() else {
            return Ok(());
        };
        match self.feed_into_stream(id, &mut body, bytes) {
            Ok((used, done)) => {
                if !done {
                    conn.req_body = Some(body);
                }
                conn.inbuf.extend_from_slice(&bytes[used..]);
            }
            Err(_) => self.reject(conn, report),
        }
        Ok(())
    }

    fn feed_h1_body(
        &mut self,
        conn: &mut Conn,
        id: u32,
        report: &mut TickReport,
    ) -> io::Result<()> {
        let Some(mut body) = conn.req_body.take() else {
            return Ok(());
        };
        match self.feed_into_stream(id, &mut body, &conn.inbuf) {
            Ok((used, done)) => {
                conn.inbuf.drain(..used);
                if !done {
                    conn.req_body = Some(body);
                }
            }
            Err(_) => self.reject(conn, report),
        }
        Ok(())
    }

    fn stage_buffered(
        &mut self,
        conn: &mut Conn,
        arena: ArenaId,
        base_off: usize,
        req: rt_net::Request<'_>,
        base: &[u8],
        head_off: usize,
        head_len: usize,
        report: &mut TickReport,
    ) -> bool {
        self.request_rx_for_body(conn, req.body().len());
        let body = match req.body_ref() {
            Some(body) if body.is_empty() => BodySource::Empty,
            Some(body) => {
                let body_off = body.as_ptr() as usize - base.as_ptr() as usize;
                let buf = ref_at(arena, base_off + body_off, body.len());
                self.reactor.acquire(buf);
                BodySource::Ref(buf)
            }
            None if req.body().is_empty() => BodySource::Empty,
            None => BodySource::Owned(req.body().to_vec()),
        };
        let lease = match &body {
            BodySource::Ref(buf) => Some(BodyLease::new(Arc::clone(&self.reactor), *buf)),
            BodySource::Owned(_) | BodySource::Empty => None,
        };
        let (head, head_slot) = stable_head(
            self,
            conn,
            RawHead {
                arena,
                base_off,
                head_off,
                head_len,
                base,
            },
        );
        let keep = req.keep_alive();
        let staged = StagedRequest {
            conn: conn.id,
            raw_head: Some(head),
            head_len: head_len as u32,
            head_slot,
            url: String::new(),
            method: String::new(),
            headers: Vec::new(),
            is_head: req.method().as_str().eq_ignore_ascii_case("HEAD"),
            trailers: Vec::new(),
            body,
            body_stream: None,
            keep_alive: keep,
            h2: false,
            lease,
        };
        conn.requests += 1;
        report.requests += 1;
        self.pending.push(staged);
        self.pending_conns.push(conn.id);
        self.pending_stream.push(None);
        keep
    }

    fn reject(&mut self, conn: &mut Conn, report: &mut TickReport) {
        let mut resp = rt_net::Response::bad_request();
        resp.header("x-parse-error", "malformed request");
        let _ = self.enqueue_response(conn, &resp);
        conn.close_after_flush = true;
        report.errors += 1;
    }
}

/// The head bytes of one request, addressed in a receive arena.
pub(crate) struct RawHead<'a> {
    pub(crate) arena: ArenaId,
    pub(crate) base_off: usize,
    pub(crate) head_off: usize,
    pub(crate) head_len: usize,
    pub(crate) base: &'a [u8],
}

/// Pin a request head into a slot JS can read after this drain. A receive-arena
/// slot goes back to the kernel ring at the end of the drain, while JS reads the
/// head later in the same tick, so such a head is copied into the connection's
/// stable plaintext slot. A head already in that slot is referenced in place.
pub(crate) fn stable_head(
    server: &mut Server,
    conn: &mut Conn,
    raw: RawHead<'_>,
) -> (rt_ring::BufRef, Option<u32>) {
    if server.plain.contains(raw.arena) {
        if let Some(slot) = server.plain.alloc() {
            let head = &raw.base[raw.head_off..raw.head_off + raw.head_len];
            server.plain.write_at(slot, 0, head);
            return (server.plain.buf_ref(slot, 0, raw.head_len), Some(slot));
        }
        // The pool is exhausted: keep the head in the read slot and stop this
        // burst before the next record can overwrite it.
        conn.head_pinned = true;
        return (
            ref_at(raw.arena, raw.base_off + raw.head_off, raw.head_len),
            None,
        );
    }
    let slot = conn.rx_slot;
    let head = &raw.base[raw.head_off..raw.head_off + raw.head_len];
    server.plain.write_at(slot, 0, head);
    (server.plain.buf_ref(slot, 0, raw.head_len), None)
}

fn ref_at(arena: ArenaId, offset: usize, len: usize) -> rt_ring::BufRef {
    rt_ring::BufRef {
        arena,
        offset: offset as u32,
        len: len as u32,
    }
}

fn has_stream_body(head: &RequestHead) -> bool {
    head.chunked || head.content_length.unwrap_or(0) > 0
}

/// Stage a request whose head was stitched in `conn.inbuf` (or parsed from the
/// HTTP/2 state machine): the metadata is materialized, not arena-referenced.
fn staged(
    conn: &Conn,
    req: rt_net::Request<'_>,
    body: BodySource,
    body_stream: Option<u32>,
    lease: Option<BodyLease>,
) -> StagedRequest {
    StagedRequest {
        conn: conn.id,
        raw_head: None,
        head_len: 0,
        head_slot: None,
        url: req.target().to_string(),
        method: req.method().as_str().to_string(),
        headers: req
            .headers()
            .iter()
            .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v).into_owned()))
            .collect(),
        is_head: req.method().as_str().eq_ignore_ascii_case("HEAD"),
        trailers: Vec::new(),
        body,
        body_stream,
        keep_alive: req.keep_alive(),
        h2: false,
        lease,
    }
}

fn buffer_head(conn: &mut Conn, bytes: &[u8]) -> bool {
    if conn.inbuf.len().saturating_add(bytes.len()) <= MAX_HEAD {
        conn.inbuf.extend_from_slice(bytes);
        return true;
    }
    conn.inbuf.clear();
    false
}
