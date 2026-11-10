use std::os::fd::AsRawFd;

use rt_net::{H1Body, ReqStream, RequestHead, MAX_REQUEST_BUFFER};
use rt_ring::{FdRef, Op};

use super::{BodyRef, ConnState, HeadRef, NetServer, PendingRequest};

/// One bounded slice of a streamed request body.
pub(crate) struct RequestBodyPull {
    pub(crate) chunks: Vec<Vec<u8>>,
    pub(crate) done: bool,
    pub(crate) cancelled: bool,
}

impl NetServer {
    /// Allocate a single-use native id for one request body.
    pub(crate) fn open_request_stream(&mut self, conn: u64) -> u32 {
        let id = self.next_request_stream;
        self.next_request_stream = self.next_request_stream.wrapping_add(1).max(1);
        self.request_streams.insert(id, ReqStream::new(conn));
        id
    }

    /// Append decoded body bytes to stream `id`.
    pub(crate) fn push_request_body(&mut self, id: u32, chunks: Vec<Vec<u8>>, done: bool) {
        if let Some(stream) = self.request_streams.get_mut(&id) {
            stream.push(chunks, done);
        }
    }

    /// Take the next bounded body slice for `id`. Pulling releases backpressure,
    /// so a paused transport is re-armed once the buffer drains below the bound.
    pub(crate) fn request_pull(&mut self, id: u32) -> RequestBodyPull {
        let Some(mut stream) = self.request_streams.remove(&id) else {
            return cancelled_pull();
        };
        let (chunks, done) = stream.pull();
        let conn = stream.conn;
        let resume = stream.buffered < MAX_REQUEST_BUFFER;
        if !done {
            self.request_streams.insert(id, stream);
        }
        if resume {
            self.resume_reads(conn);
        }
        RequestBodyPull {
            chunks,
            done,
            cancelled: false,
        }
    }

    /// Abort a request body. HTTP/1.1 has no in-band cancellation, so an
    /// incomplete body closes the connection; a complete one is just freed.
    pub(crate) fn request_cancel(&mut self, id: u32) {
        let Some(stream) = self.request_streams.remove(&id) else {
            return;
        };
        if stream.done {
            return;
        }
        if let Some(conn) = self.cget_mut(stream.conn) {
            conn.close_after_flush = true;
        }
    }

    /// Free a request body once its handler has responded. Unconsumed data is
    /// discarded; an incomplete body closes the connection.
    pub(crate) fn finish_request_stream(&mut self, id: Option<u32>) {
        let Some(id) = id else {
            return;
        };
        match self.request_streams.get(&id) {
            Some(stream) if stream.done => {
                self.request_streams.remove(&id);
            }
            Some(_) => self.request_cancel(id),
            None => {}
        }
    }

    /// Stop reading a connection whose current streamed body has filled its
    /// buffer.
    pub(crate) fn pause_reads_if_full(&mut self, cid: u64) {
        if self.request_stream_paused(cid) {
            self.pause_reads(cid);
        }
    }

    /// Drop every request body owned by a closed connection.
    pub(crate) fn drop_conn_requests(&mut self, cid: u64) {
        self.request_streams.retain(|_, stream| stream.conn != cid);
    }

    fn request_stream_paused(&self, cid: u64) -> bool {
        let Some(conn) = self.cget(cid) else {
            return false;
        };
        let Some(body) = conn.req_body.as_ref() else {
            return false;
        };
        self.request_streams
            .get(&body.id())
            .is_some_and(|stream| stream.buffered >= MAX_REQUEST_BUFFER)
    }

    fn pause_reads(&mut self, cid: u64) {
        let Some(conn) = self.cget(cid) else {
            return;
        };
        if conn.read_paused {
            return;
        }
        let op = conn.recv_op;
        self.drain_op_refs(cid, op);
        self.recv_index.remove(&op);
        let _ = self.reactor.submit(Op::Cancel { target: op });
        if let Some(conn) = self.cget_mut(cid) {
            conn.read_paused = true;
        }
    }

    /// Consume refs the kernel already delivered for `op`, so cancelling a
    /// paused read does not strand provided buffers. They are held for the
    /// tick, exactly like a normal read pump.
    fn drain_op_refs(&mut self, cid: u64, op: rt_ring::OpId) {
        for r in self.reactor.take_refs(op) {
            let stitched = self.cget(cid).map(|c| !c.inbuf.is_empty()).unwrap_or(false);
            if stitched {
                let bytes = {
                    let arena = self.reactor.arena(r.arena);
                    arena[r.offset as usize..(r.offset as usize + r.len as usize)].to_vec()
                };
                self.consume_stitched(cid, &bytes);
            } else {
                let bytes = {
                    let arena = self.reactor.arena(r.arena);
                    arena[r.offset as usize..(r.offset as usize + r.len as usize)].to_vec()
                };
                self.consume_slot(cid, r, &bytes);
            }
            self.held_recv.push(r);
        }
    }

    fn resume_reads(&mut self, cid: u64) {
        let Some(conn) = self.cget(cid) else {
            return;
        };
        if !conn.read_paused {
            return;
        }
        let fd = conn.socket.as_raw_fd();
        let Ok(op) = self.reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) else {
            // A failed re-arm must not leave the connection marked paused: that
            // is a permanently deaf connection. Close it once its output drains.
            if let Some(conn) = self.cget_mut(cid) {
                conn.read_paused = false;
                conn.close_after_flush = true;
            }
            return;
        };
        self.recv_index.insert(op, cid);
        if let Some(conn) = self.cget_mut(cid) {
            conn.recv_op = op;
            conn.read_paused = false;
        }
    }
}

/// Stage a streaming HTTP/1.1 request: the head is dispatched immediately and
/// the body is decoded by `conn.req_body`.
pub(crate) fn stage_h1(
    server: &mut NetServer,
    conn: &mut ConnState,
    head: RequestHead,
    raw: &[u8],
) {
    let id = server.open_request_stream(conn.id);
    let body = H1Body::from_head(id, &head);
    let staged = PendingRequest {
        conn: conn.id,
        keep_alive: conn.keep_alive && head.keep_alive,
        head: HeadRef::Owned(raw.to_vec()),
        body: BodyRef::Empty,
        body_stream: Some(id),
    };
    conn.req_body = body;
    server.pending.push(staged);
}

/// Feed the current buffer to the connection's streamed body. Returns the bytes
/// consumed and whether the body completed.
pub(crate) fn feed_h1_body(
    server: &mut NetServer,
    conn: &mut ConnState,
    bytes: &[u8],
) -> Result<(usize, bool), rt_net::ParseError> {
    let Some(mut body) = conn.req_body.take() else {
        return Ok((0, true));
    };
    let id = body.id();
    let mut chunks = Vec::new();
    let (used, done) = body.feed(bytes, &mut chunks)?;
    server.push_request_body(id, chunks, done);
    if !done {
        conn.req_body = Some(body);
    }
    Ok((used, done))
}

fn cancelled_pull() -> RequestBodyPull {
    RequestBodyPull {
        chunks: Vec::new(),
        done: true,
        cancelled: true,
    }
}
