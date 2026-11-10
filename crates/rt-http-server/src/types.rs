use std::sync::Arc;

use rt_ring::{BufRef, Reactor};

use super::ConnId;

/// Release-on-drop ownership of a plaintext-arena ref acquired for a staged body.
/// Only the server's pending entry holds one; dispatched snapshots do not.
pub(crate) struct BodyLease {
    reactor: Arc<Reactor>,
    buf: BufRef,
}

impl BodyLease {
    pub(crate) fn new(reactor: Arc<Reactor>, buf: BufRef) -> Self {
        Self { reactor, buf }
    }
}

impl Drop for BodyLease {
    fn drop(&mut self) {
        self.reactor.release(self.buf);
    }
}

impl std::fmt::Debug for BodyLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BodyLease").field("buf", &self.buf).finish()
    }
}

impl PartialEq for BodyLease {
    fn eq(&self, other: &Self) -> bool {
        self.buf == other.buf
    }
}

impl Eq for BodyLease {}

/// Where a staged request's body lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodySource {
    /// Zero-copy: a sub-range of a plaintext-arena slot (an arena `BufRef`).
    Ref(BufRef),
    /// The request spanned records and was stitched with an explicit copy.
    Owned(Vec<u8>),
    /// No body.
    Empty,
}

/// A request staged for the JS handler by [`Server::dispatch`](super::Server::dispatch).
#[derive(Debug, PartialEq, Eq)]
pub struct StagedRequest {
    /// The connection the request arrived on (for a WebSocket upgrade).
    pub conn: ConnId,
    /// The raw head bytes, referenced in place in the plaintext arena. Set on
    /// the HTTP/1.1 fast path, where `url`/`method`/`headers` stay empty and the
    /// JS `Request` parses them lazily on first access — a handler that never
    /// reads them costs no string allocation or copy.
    pub raw_head: Option<BufRef>,
    /// Length of the raw head (`raw_head` covers exactly these bytes).
    pub head_len: u32,
    /// A plaintext-arena slot holding a copied raw head. The slot is returned to
    /// the pool on the next dispatch, after JS has copied the head bytes.
    pub head_slot: Option<u32>,
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    /// Whether the method was `HEAD`, so a body is never serialized for it.
    pub is_head: bool,
    /// HTTP/2 request trailers (empty for HTTP/1.1 and requests without them).
    pub trailers: Vec<(String, String)>,
    pub body: BodySource,
    /// A single-use native id for a streamed request body. `None` means the
    /// body (if any) is complete in `body`.
    pub body_stream: Option<u32>,
    pub keep_alive: bool,
    /// Whether the request arrived over HTTP/2 (`false` for HTTP/1.1).
    pub h2: bool,
    /// Keeps an acquired `BodySource::Ref` alive until this request is consumed.
    /// `None` on a dispatched snapshot or a copied body.
    pub(crate) lease: Option<BodyLease>,
}

/// The requests drained for a server since the last dispatch.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DrainedRequests {
    pub connections: u32,
    pub requests: Vec<StagedRequest>,
}

/// A response descriptor submitted back through [`Server::respond`](super::Server::respond).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseDescriptor {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Whether the handler marked this response an SSE stream.
    pub sse: bool,
    /// The native cell driving the stream, when `sse` is set.
    ///
    /// When `sse` is false this field carries the id of a **streaming response
    /// body** opened with [`Server::stream_open`](super::Server::stream_open).
    /// The id is single-use and released when the stream ends, errors, or the
    /// connection closes.
    pub sse_cell: Option<u32>,
}

impl ResponseDescriptor {
    /// Wire sentinel: the handler for this slot is still pending. `respond`
    /// keeps the matching request queued instead of consuming it, so a slow
    /// async handler cannot block later responses (HTTP/1.1 and HTTP/2).
    pub fn is_deferred(&self) -> bool {
        self.status == 0
    }

    /// A response whose body is pulled from stream `stream`.
    pub fn streaming(status: u16, headers: Vec<(String, String)>, stream: u32) -> Self {
        Self {
            status,
            headers,
            body: Vec::new(),
            sse: false,
            sse_cell: Some(stream),
        }
    }
}

/// What one tick produced.
#[derive(Debug, Default, Clone)]
pub struct TickReport {
    /// Connections accepted.
    pub accepted: usize,
    /// Requests parsed and staged.
    pub requests: usize,
    /// Responses serialized (queued for encryption/send).
    pub responses: usize,
    /// SSE event frames emitted.
    pub events: usize,
    /// Requests rejected as unparseable or connections dropped on error.
    pub errors: usize,
    /// Connections closed.
    pub closed: usize,
}
