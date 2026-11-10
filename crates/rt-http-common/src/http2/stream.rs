//! Per-stream state for the HTTP/2 server.

use super::flow::Window;

/// A request body staged for JS. `Range` names a sub-slice of the plaintext
/// arena slot the connection parsed in place — the zero-copy path. `Owned` is
/// the explicit-copy fallback (a body that spanned reads or frames).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Empty,
    Range { off: usize, len: usize },
    Owned(Vec<u8>),
}

/// A request whose body is fully received, waiting to be staged.
pub struct ReadyRequest {
    pub id: u32,
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub trailers: Vec<(String, String)>,
    pub body: Body,
}

/// A request-body event produced while frames arrive. `Head` is emitted once
/// the head is complete and the body has not ended in the same read; the body is
/// then delivered as `Data` events until `End` (or `Cancel` on reset).
pub enum RequestEvent {
    Head(ReadyRequest),
    Data { id: u32, data: Vec<u8> },
    End { id: u32 },
    Cancel { id: u32 },
}

pub struct Stream {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub trailers: Vec<(String, String)>,
    pub body: Body,
    /// Set once the request body (or a bodyless head) is complete.
    pub complete: bool,
    /// Head was handed to the server as a streaming request.
    pub head_sent: bool,
    /// Received body bytes not yet acknowledged with `WINDOW_UPDATE`.
    pub unacked: usize,
    pub send_window: Window,
    /// Outbound DATA blocked on flow control, awaiting a `WINDOW_UPDATE`.
    pub pending: Vec<u8>,
    pub pending_end: bool,
}

impl Stream {
    pub fn new(
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        initial_window: i64,
    ) -> Self {
        Self {
            method,
            target,
            headers,
            trailers: Vec::new(),
            body: Body::Empty,
            complete: false,
            head_sent: false,
            unacked: 0,
            send_window: Window::new(initial_window),
            pending: Vec::new(),
            pending_end: false,
        }
    }
}
