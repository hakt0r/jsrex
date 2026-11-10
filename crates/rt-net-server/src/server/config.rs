use std::net::SocketAddr;
use std::path::PathBuf;

use rt_signals::Update;

use rt_net_common::http::{Request, Response};

/// A live connection's stable identifier.
pub type ConnId = u64;

/// Where a server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bind {
    /// A TCP address (`127.0.0.1:0` picks an ephemeral port).
    Tcp(SocketAddr),
    /// A Unix-domain socket path.
    Unix(PathBuf),
}

/// Configuration for [`serve`](super::serve).
#[derive(Debug, Clone)]
pub struct ServeConfig {
    pub bind: Bind,
    /// `listen(2)` backlog.
    pub backlog: i32,
    /// Bind the listener with `SO_REUSEPORT` so several runtimes/threads can
    /// listen on the same `addr:port` and let the kernel load-balance accepts.
    pub reuse_port: bool,
}

impl ServeConfig {
    /// Listen on `127.0.0.1:<port>`.
    pub fn on_port(port: u16) -> Self {
        Self::on_addr(SocketAddr::from(([127, 0, 0, 1], port)))
    }

    /// Listen on an explicit TCP address.
    pub fn on_addr(addr: SocketAddr) -> Self {
        Self {
            bind: Bind::Tcp(addr),
            backlog: 1024,
            reuse_port: false,
        }
    }

    /// Listen on a Unix-domain socket.
    pub fn unix(path: impl Into<PathBuf>) -> Self {
        Self {
            bind: Bind::Unix(path.into()),
            backlog: 1024,
            reuse_port: false,
        }
    }

    /// Enable `SO_REUSEPORT` (TCP listeners only).
    pub fn reuse_port(mut self) -> Self {
        self.reuse_port = true;
        self
    }

    /// Override the `listen(2)` backlog.
    pub fn backlog(mut self, backlog: i32) -> Self {
        self.backlog = backlog;
        self
    }
}

/// A read-only view of one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: ConnId,
    pub peer: Option<SocketAddr>,
    /// Requests served on this connection so far.
    pub requests: u64,
    pub open: bool,
}

/// Produces a [`Response`] for a borrowed [`Request`].
///
/// Implemented for any `FnMut(&Request) -> Response`, so a closure or plain
/// `fn` is a handler.
pub trait Handler {
    fn handle(&mut self, request: &Request<'_>) -> Response;
}

impl<F> Handler for F
where
    F: for<'a, 'b> FnMut(&'a Request<'b>) -> Response,
{
    fn handle(&mut self, request: &Request<'_>) -> Response {
        self(request)
    }
}

/// What one tick produced.
///
/// [`batch`](Self::batch) is the tick's single drained signal batch: the caller
/// applies it inside one `batch()`. Invariant: one CQ drain ⇒ one effect flush.
#[derive(Debug, Default, Clone)]
pub struct TickReport {
    /// Completion-queue entries reaped this tick.
    pub completions: usize,
    /// Connections accepted.
    pub accepted: usize,
    /// Requests parsed and handled.
    pub requests: usize,
    /// Responses serialized (queued for send).
    pub responses: usize,
    /// SSE event frames emitted.
    pub events: usize,
    /// Requests rejected as unparseable.
    pub errors: usize,
    /// Connections closed.
    pub closed: usize,
    /// The single drained update batch for this tick.
    pub batch: Vec<Update>,
}
