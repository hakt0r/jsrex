//! The `fetch` client: an HTTP/1.1 request/response over `rt_ring`, zero-copy.
//!
//! The request is serialized **into a transmit arena slot** and sent as an
//! `Op::Send { buf: BufRef }`; the response is read **into the receive arena**
//! and handed back as a [`BufRef`] (or, when it spans receive slots, as an
//! explicitly copied [`FetchedBody::Owned`]). No kernel payload byte is copied
//! on the common path.

use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{BufRef, Completion, FdRef, Op, OpId, Reactor};

use crate::dns;
use rt_net_common::arena::{self, TxArena};
use rt_net_common::http::{Headers, Method, Version};
use rt_net_common::sys;
use rt_net_common::url::Url;

pub(crate) mod transfer;
use transfer::{connect_any, recv_response, send_request};

mod body;
pub mod chunk;
mod decode;
mod guard;
mod h1;
mod head;
pub(crate) mod stream;
mod upload;

pub use decode::BodyDecoder;
pub use h1::{start as start_stream, Started as FetchStarted};
pub use head::{parse_head, BodyKind, ParsedHead};
pub use stream::{cancel_stream, pull_stream, register_stream, BodyStream, Chunk, Pulled};
pub use upload::{cancel_upload, push_upload, register_upload};

/// Default per-request budget covering connect, send, and recv.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Slots in the client's transmit arena.
const CLIENT_TX_COUNT: usize = 8;

/// A client request. `url` is absolute; `headers`/`body` are optional.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    pub method: Method<'static>,
    pub url: String,
    pub headers: Headers,
    pub body: Vec<u8>,
    /// Stream the body from this upload id instead of `body`, re-framing it as
    /// `transfer-encoding: chunked` so a length is never guessed.
    pub body_stream: Option<u32>,
    pub timeout: Duration,
}

impl FetchRequest {
    /// A `GET` for `url`.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Headers::new(),
            body: Vec::new(),
            body_stream: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// A `POST` with `body` for `url`.
    pub fn post(url: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Headers::new(),
            body: body.into(),
            body_stream: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Set a header.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) -> Self {
        self.headers.insert(name, value);
        self
    }

    /// Override the timeout.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Where a fetched response's body lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchedBody {
    /// Zero-copy: the body is a sub-range of a receive-arena slot. Release each
    /// ref with [`Reactor::release`] when done reading.
    Arena(Vec<BufRef>),
    /// The response spanned multiple receive slots and was stitched with an
    /// explicit copy.
    Owned(Vec<u8>),
}

/// A response returned by [`fetch`]: owned metadata plus a body that may be an
/// arena reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedResponse {
    pub status: u16,
    pub reason: String,
    pub version: Version,
    pub headers: Headers,
    pub body: FetchedBody,
}

impl FetchedResponse {
    /// The body length in bytes.
    pub fn body_len(&self) -> usize {
        match &self.body {
            FetchedBody::Arena(refs) => refs.iter().map(|r| r.len as usize).sum(),
            FetchedBody::Owned(bytes) => bytes.len(),
        }
    }

    /// Whether the body is a zero-copy arena reference.
    pub fn body_is_ref(&self) -> bool {
        matches!(self.body, FetchedBody::Arena(_))
    }

    /// The body as slices — zero-copy for [`FetchedBody::Arena`].
    pub fn body_slices<'a>(&'a self, reactor: &'a Reactor) -> Vec<&'a [u8]> {
        match &self.body {
            FetchedBody::Arena(refs) => refs
                .iter()
                .map(|r| &reactor.arena(r.arena)[r.offset as usize..(r.offset + r.len) as usize])
                .collect(),
            FetchedBody::Owned(bytes) => vec![bytes.as_slice()],
        }
    }

    /// Copy the whole body into one `Vec`.
    pub fn body_bytes(&self, reactor: &Reactor) -> Vec<u8> {
        match &self.body {
            FetchedBody::Owned(bytes) => bytes.clone(),
            FetchedBody::Arena(refs) => {
                let mut out = Vec::with_capacity(self.body_len());
                for r in refs {
                    out.extend_from_slice(
                        &reactor.arena(r.arena)[r.offset as usize..(r.offset + r.len) as usize],
                    );
                }
                out
            }
        }
    }

    /// Release any arena refs the body holds (no-op for [`FetchedBody::Owned`]).
    pub fn release(&self, reactor: &Reactor) {
        if let FetchedBody::Arena(refs) = &self.body {
            for r in refs {
                reactor.release(*r);
            }
        }
    }
}

/// Await `want` and return its completion together with the payload refs it
/// delivered. The refs are taken before the watch is dropped, because
/// `unwatch_op` releases any ref nobody took; taking them afterwards would lose
/// the payload.
pub(crate) async fn await_op_refs(
    reactor: &Reactor,
    want: OpId,
    deadline: Instant,
) -> io::Result<(Completion, Vec<BufRef>)> {
    reactor.watch_op(want);
    let _guard = AwaitGuard { reactor, op: want };
    let mut scratch: Vec<Completion> = Vec::new();
    loop {
        if let Some(completion) = reactor.take_completion(want) {
            let refs = reactor.take_refs(want);
            return Ok((completion, refs));
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "rt-net fetch: operation timed out",
            ));
        };
        reactor.wait(remaining).await?;
        reactor.drain_fresh(&mut scratch);
        reactor.defer(std::mem::take(&mut scratch));
    }
}

/// Stops watching an op on every exit path.
struct AwaitGuard<'a> {
    reactor: &'a Reactor,
    op: OpId,
}

impl Drop for AwaitGuard<'_> {
    fn drop(&mut self) {
        self.reactor.unwatch_op(self.op);
    }
}

/// Bound on how long a cancelled op may take to settle.
const QUIESCE: Duration = Duration::from_secs(1);

/// Cancel `op` and wait for its terminal completion, releasing any refs it
/// delivered. A socket is only closed after this: an armed op holds the file,
/// so closing first leaves a reader-less socket behind.
pub(crate) async fn cancel_and_reap(reactor: &Reactor, op: OpId) {
    for r in quiesce(reactor, op).await {
        reactor.release(r);
    }
}

/// Like [`cancel_and_reap`], but returns the bytes the receive had already taken
/// off the socket instead of dropping them.
///
/// A multishot receive can produce a data CQE between the completion its caller
/// consumed and the cancel. Those bytes are gone from the socket, so releasing
/// their arena slots loses data — for a WebSocket that is an entire frame.
pub(crate) async fn cancel_and_reap_bytes(reactor: &Reactor, op: OpId) -> Vec<u8> {
    let mut bytes = Vec::new();
    for r in quiesce(reactor, op).await {
        let arena = reactor.arena(r.arena);
        bytes.extend_from_slice(&arena[r.offset as usize..(r.offset + r.len) as usize]);
        reactor.release(r);
    }
    bytes
}

async fn quiesce(reactor: &Reactor, op: OpId) -> Vec<BufRef> {
    reactor.unwatch_op(op);
    let cancel = reactor.submit(Op::Cancel { target: op }).ok();
    reactor.watch_op(op);
    if let Some(cancel) = cancel {
        reactor.watch_op(cancel);
    }
    let deadline = Instant::now() + QUIESCE;
    loop {
        if reactor.take_completion(op).is_some() {
            break;
        }
        if let Some(cancel) = cancel {
            if let Some(completion) = reactor.take_completion(cancel) {
                if completion.result == -libc::ENOENT {
                    break;
                }
            }
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if reactor.wait_watched(&[op], remaining).await.is_err() {
            break;
        }
    }
    reactor.unwatch_op(op);
    if let Some(cancel) = cancel {
        reactor.unwatch_op(cancel);
    }
    reactor.take_refs(op)
}

/// Fetch `url` with a `GET`.
pub async fn fetch(reactor: &Arc<Reactor>, url: &str) -> io::Result<FetchedResponse> {
    fetch_with(reactor, &FetchRequest::get(url)).await
}

/// Perform `request` and return the response.
///
/// Only `http` URLs are supported; `https` fails with a clear message (TLS is a
/// later stage). The host is resolved through [`dns`], and each resolved
/// address is tried in order until one connects.
pub async fn fetch_with(
    reactor: &Arc<Reactor>,
    request: &FetchRequest,
) -> io::Result<FetchedResponse> {
    let url = Url::parse(&request.url)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    if url.scheme != "http" {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "rt-net fetch: scheme {:?} requires TLS, which is a later stage",
                url.scheme
            ),
        ));
    }
    let addrs = dns::resolve(&url.host, url.port).await?;
    let deadline = Instant::now() + request.timeout;

    arena::ensure_recv_arena(reactor)?;
    let mut tx = TxArena::new(Arc::clone(reactor), arena::TX_SLOT, CLIENT_TX_COUNT)?;

    let fd = connect_any(reactor, &addrs, deadline).await?;

    if let Err(e) = send_request(reactor, &mut tx, fd, request, &url, deadline).await {
        sys::close(fd);
        return Err(e);
    }

    let recv_op = match reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    };
    let outcome = recv_response(reactor, recv_op, deadline).await;
    cancel_and_reap(reactor, recv_op).await;
    sys::close(fd);
    outcome
}
