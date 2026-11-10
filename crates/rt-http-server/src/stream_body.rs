use std::sync::Arc;

use rt_net::ParseError;

use rt_http_common::arena;
use rt_http_common::arena::SlotArena;

use super::stream::{
    BodyView, H1Body, ReqStream, RequestAllState, RequestBody, RequestPull, MAX_REQUEST_BUFFER,
};
use super::{Conn, ConnId, Server};

const PULL_LIMIT: usize = 64 * 1024;

impl Server {
    /// Allocate a single-use native id for one request body. `hint` is the
    /// declared body length, so the buffer is sized once instead of growing.
    pub(crate) fn open_request_stream(
        &mut self,
        conn: ConnId,
        h2: Option<u32>,
        hint: usize,
    ) -> u32 {
        let id = self.next_request_stream;
        self.next_request_stream = self.next_request_stream.wrapping_add(1).max(1);
        self.request_streams.insert(
            id,
            ReqStream {
                conn,
                h2,
                body: Vec::with_capacity(hint),
                read: 0,
                wants_all: false,
                done: false,
                cancelled: false,
            },
        );
        id
    }

    /// Decode `buf` straight into stream `id`'s body buffer, so a body is
    /// appended without an intermediate chunk list.
    pub(crate) fn feed_into_stream(
        &mut self,
        id: u32,
        body: &mut H1Body,
        buf: &[u8],
    ) -> Result<(usize, bool), ParseError> {
        let Some(stream) = self.request_streams.get_mut(&id) else {
            return Ok((buf.len(), true));
        };
        let mut out = std::mem::take(&mut stream.body);
        let fed = body.feed(buf, &mut out);
        stream.body = out;
        if let Ok((_, done)) = fed {
            stream.done |= done;
        }
        fed
    }

    /// Append decoded body bytes to stream `id`.
    pub(crate) fn push_request_body(&mut self, id: u32, bytes: &[u8], done: bool) {
        let Some(stream) = self.request_streams.get_mut(&id) else {
            return;
        };
        stream.body.extend_from_slice(bytes);
        stream.done |= done;
    }

    /// How far `id`'s whole-body read has got. Marks the stream as wanting the
    /// whole body, so the transport never pauses on a consumer that will not pull.
    pub fn request_all_state(&mut self, id: u32) -> RequestAllState {
        let Some(stream) = self.request_streams.get_mut(&id) else {
            return RequestAllState {
                cancelled: true,
                ..RequestAllState::default()
            };
        };
        if stream.cancelled {
            return RequestAllState {
                cancelled: true,
                ..RequestAllState::default()
            };
        }
        stream.wants_all = true;
        RequestAllState {
            buffered: stream.buffered() as u64,
            done: stream.done,
            cancelled: false,
        }
    }

    /// Move a completed body out. `None` while bytes are still outstanding.
    pub fn request_take(&mut self, id: u32) -> Option<RequestBody> {
        let stream = self.request_streams.get(&id)?;
        if !stream.done || stream.cancelled {
            return None;
        }
        let mut stream = self.request_streams.remove(&id)?;
        let buffered = stream.buffered();
        let bytes = if stream.read == 0 {
            std::mem::take(&mut stream.body)
        } else {
            stream.body[stream.read..].to_vec()
        };
        if buffered > 0 {
            self.ack_request(stream.conn, stream.h2, buffered);
        }
        Some(match self.body_view(&bytes) {
            Some(view) => {
                self.stream_body_slots.insert(id, view.slot);
                RequestBody::View(view)
            }
            None => RequestBody::Bytes(bytes),
        })
    }

    /// Give a request-body slot back once JS released its view. Idempotent: the
    /// request lifecycle releases first, and a later JS release is a no-op.
    pub fn release_body_slot(&mut self, slot: u32) {
        self.free_body_slot(slot);
    }

    fn free_body_slot(&mut self, slot: u32) {
        if !self.body_slots_live.remove(&slot) {
            return;
        }
        // Drop every ownership entry naming this slot, so a later release (or a
        // request that outlived the JS view) cannot free a recycled slot.
        self.stream_body_slots.retain(|_, held| *held != slot);
        self.buffered_body_slots.retain(|_, held| *held != slot);
        if let Some(arena) = self.upload.as_ref() {
            arena.free(slot);
        }
    }

    /// Copy a buffered body from the receive arena into the body arena, so a
    /// whole-body read hands JS an arena view instead of a fresh V8 buffer.
    /// `None` when the body does not fit a slot, the pool is exhausted, or the
    /// connection already holds one (a pipelined request falls back to a copy).
    pub fn own_body_ref(&mut self, conn: ConnId, src: rt_ring::BufRef) -> Option<BodyView> {
        let len = src.len as usize;
        if len == 0 || len > arena::BODY_SLOT {
            return None;
        }
        let start = src.offset as usize;
        if start.checked_add(len)? > self.reactor.arena(src.arena).len() {
            return None;
        }
        if self.buffered_body_slots.contains_key(&conn) {
            return None;
        }
        let base = self.arena_bases().base_of(src.arena)?;
        let ptr = (base as *const u8).wrapping_add(start);
        let view = self.body_slot(len)?;
        let upload = self.upload.as_ref()?;
        // SAFETY: `ptr` names `len` bytes in a live arena the server holds (the
        // bounds were checked above); the destination slot is exclusively ours
        // until JS releases the view.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        upload.write_at(view.slot, 0, bytes);
        self.buffered_body_slots.insert(conn, view.slot);
        Some(view)
    }

    /// Release a connection's buffered body slot once its request is answered.
    pub(crate) fn release_buffered_body(&mut self, conn: ConnId) {
        if let Some(slot) = self.buffered_body_slots.remove(&conn) {
            self.free_body_slot(slot);
        }
    }

    /// Reserve a body-arena slot for `len` bytes and describe its view.
    fn body_slot(&mut self, len: usize) -> Option<BodyView> {
        if len == 0 || len > arena::BODY_SLOT {
            return None;
        }
        self.ensure_upload();
        let slot = self
            .upload
            .as_mut()?
            .alloc_growing(arena::MAX_BODY_CHUNKS)?;
        let upload = self.upload.as_ref()?;
        let r = upload.buf_ref(slot, 0, len);
        self.body_slots_live.insert(slot);
        Some(BodyView {
            arena: r.arena,
            offset: r.offset,
            len: r.len,
            slot,
        })
    }

    fn ensure_upload(&mut self) {
        if self.upload.is_none() {
            self.upload = SlotArena::new(
                Arc::clone(&self.reactor),
                arena::BODY_SLOT,
                arena::BODY_COUNT,
            )
            .ok();
        }
    }

    /// Copy `bytes` into the body arena and describe the view. `None` for a body
    /// too large for a slot or when the pool is exhausted, so the caller keeps
    /// the owned bytes. One native copy replaces the per-request V8 buffer that
    /// used to drive V8's external-memory collector.
    fn body_view(&mut self, bytes: &[u8]) -> Option<BodyView> {
        let view = self.body_slot(bytes.len())?;
        let upload = self.upload.as_ref()?;
        upload.write_at(view.slot, 0, bytes);
        Some(view)
    }

    /// Take the next bounded body chunk for `id`. Pulling HTTP/2 bytes also
    /// acknowledges them, reopening the peer's flow-control windows.
    pub fn request_pull(&mut self, id: u32) -> RequestPull {
        let Some(mut stream) = self.request_streams.remove(&id) else {
            return RequestPull {
                chunks: Vec::new(),
                done: true,
                cancelled: true,
            };
        };
        if stream.cancelled {
            return RequestPull {
                chunks: Vec::new(),
                done: true,
                cancelled: true,
            };
        }

        let end = (stream.read + PULL_LIMIT).min(stream.body.len());
        let total = end - stream.read;
        let chunks = if total == 0 {
            Vec::new()
        } else {
            vec![stream.body[stream.read..end].to_vec()]
        };
        stream.read = end;
        if stream.read == stream.body.len() {
            stream.body.clear();
            stream.read = 0;
        }

        let done = stream.done && stream.read == 0;
        let (conn, h2) = (stream.conn, stream.h2);
        if !done {
            self.request_streams.insert(id, stream);
        }
        if total > 0 {
            self.ack_request(conn, h2, total);
        }
        RequestPull {
            chunks,
            done,
            cancelled: false,
        }
    }

    /// Abort a request body: reset the HTTP/2 stream, or close HTTP/1.1 (the
    /// remaining body has no in-band cancellation and would desync the parser).
    pub fn request_cancel(&mut self, id: u32) {
        if let Some(slot) = self.stream_body_slots.remove(&id) {
            self.free_body_slot(slot);
        }
        let Some(stream) = self.request_streams.remove(&id) else {
            return;
        };
        let Some(conn) = self.conns.get_mut(&stream.conn) else {
            return;
        };
        match stream.h2 {
            Some(h2) => {
                if let Some(state) = conn.h2.as_mut() {
                    state.conn.reset_stream(h2);
                }
            }
            None => conn.close_after_flush = true,
        }
        self.flush_now();
    }

    /// Free a request body once its handler has responded. Unconsumed data is
    /// discarded; an incomplete HTTP/1.1 body closes the connection.
    pub(crate) fn finish_request_stream(&mut self, id: Option<u32>) {
        let Some(id) = id else {
            return;
        };
        if let Some(slot) = self.stream_body_slots.remove(&id) {
            self.free_body_slot(slot);
        };
        let Some(stream) = self.request_streams.get(&id) else {
            return;
        };
        if stream.done {
            let (conn, h2, buffered) = (stream.conn, stream.h2, stream.buffered());
            self.request_streams.remove(&id);
            if buffered > 0 {
                self.ack_request(conn, h2, buffered);
            }
        } else {
            self.request_cancel(id);
        }
    }

    /// Whether this connection's current HTTP/1.1 request body has filled its
    /// buffer and the transport should stop reading.
    pub(crate) fn request_stream_paused(&self, conn: &Conn) -> bool {
        let Some(body) = conn.req_body.as_ref() else {
            return false;
        };
        self.request_streams
            .get(&body.id())
            .is_some_and(|stream| !stream.wants_all && stream.buffered() >= MAX_REQUEST_BUFFER)
    }

    pub(crate) fn request_stream_for_h2(&self, conn: ConnId, h2: u32) -> Option<u32> {
        self.request_streams
            .iter()
            .find(|(_, stream)| stream.conn == conn && stream.h2 == Some(h2))
            .map(|(id, _)| *id)
    }

    /// Drop every request body owned by a closed connection. The next pull
    /// reports `cancelled`, which errors the JS reader, and native state is gone.
    pub(crate) fn drop_conn_requests(&mut self, cid: ConnId) {
        self.release_buffered_body(cid);
        let ids: Vec<u32> = self
            .request_streams
            .iter()
            .filter(|(_, stream)| stream.conn == cid)
            .map(|(id, _)| *id)
            .collect();
        let slots: Vec<u32> = ids
            .iter()
            .filter_map(|id| self.stream_body_slots.remove(id))
            .collect();
        for slot in slots {
            self.free_body_slot(slot);
        }
        self.request_streams.retain(|_, stream| stream.conn != cid);
    }

    fn ack_request(&mut self, cid: ConnId, h2: Option<u32>, n: usize) {
        let Some(h2) = h2 else {
            return;
        };
        let Some(mut conn) = self.conns.remove(&cid) else {
            return;
        };
        if let Some(state) = conn.h2.as_mut() {
            state.conn.ack_request(h2, n);
        }
        self.conns.insert(cid, conn);
        self.flush_h2_now();
    }
}
