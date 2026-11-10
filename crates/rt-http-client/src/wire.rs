use std::io;
use std::time::Instant;

use rt_net::{FetchRequest, FetchedBody, FetchedResponse, Headers, Url, Version};
use rt_ring::{Completion, OpId, Reactor};

/// A response head with owned metadata (copied bytes are header *metadata*, not
/// payload).
pub(crate) struct FetchedHead {
    status: u16,
    reason: String,
    version: Version,
    headers: Headers,
}

impl FetchedHead {
    pub(crate) fn into_response(self, body: FetchedBody) -> FetchedResponse {
        FetchedResponse {
            status: self.status,
            reason: self.reason,
            version: self.version,
            headers: self.headers,
            body,
        }
    }
}

/// Parse a response out of `bytes`, returning the owned head plus the body's
/// `(offset-within-buffer, len)` — or `None` if incomplete.
pub(crate) fn parse_slot(
    bytes: &[u8],
    eof: bool,
) -> Result<Option<(FetchedHead, u32, u32)>, rt_net::ParseError> {
    let Some((view, _used)) = rt_net::parse_response(bytes, eof)? else {
        return Ok(None);
    };
    let within = view.body.as_ptr() as usize - bytes.as_ptr() as usize;
    let mut headers = Headers::with_capacity(view.headers.len());
    for (name, value) in view.headers.iter() {
        headers.append(name.to_string(), value.to_vec());
    }
    let head = FetchedHead {
        status: view.status,
        reason: view.reason.to_string(),
        version: view.version,
        headers,
    };
    Ok(Some((head, within as u32, view.body.len() as u32)))
}

/// Serialize `request`'s origin-form HTTP/1.1 head (and nothing else).
///
/// A `streamed` request carries `transfer-encoding: chunked` and drops any
/// length/framing headers the caller set, so the body can be produced after the
/// head without knowing its size.
pub(crate) fn serialize_head(request: &FetchRequest, url: &Url, streamed: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(request.method.as_str().as_bytes());
    out.push(b' ');
    out.extend_from_slice(url.request_target().as_bytes());
    out.extend_from_slice(b" HTTP/1.1\r\n");
    if !request.headers.contains("host") {
        out.extend_from_slice(b"Host: ");
        out.extend_from_slice(url.host_header().as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    for (name, value) in request.headers.iter() {
        if streamed && is_framing_header(name) {
            continue;
        }
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    }
    if streamed {
        out.extend_from_slice(b"Transfer-Encoding: chunked\r\n");
    } else if !request.body.is_empty() && !request.headers.contains("content-length") {
        out.extend_from_slice(b"Content-Length: ");
        out.extend_from_slice(request.body.len().to_string().as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    if !request.headers.contains("connection") {
        out.extend_from_slice(b"Connection: close\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// One HTTP/1.1 chunk frame: size line, payload, CRLF.
pub(crate) fn chunk_frame(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 16);
    out.extend_from_slice(format!("{:x}\r\n", bytes.len()).as_bytes());
    out.extend_from_slice(bytes);
    out.extend_from_slice(b"\r\n");
    out
}

fn is_framing_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("content-length") || name.eq_ignore_ascii_case("transfer-encoding")
}

/// Disable Nagle on a client socket: HTTP/2 emits several small control frames
/// (SETTINGS ACK, WINDOW_UPDATE) per response, and Nagle + delayed-ACK would add
/// ~40 ms per request on an otherwise idle persistent connection.
pub(crate) fn set_nodelay(fd: i32) {
    let one: libc::c_int = 1;
    // SAFETY: `fd` is a live socket and the option value is a valid `c_int`.
    unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_NODELAY,
            (&one as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

/// Drain/wait until the completion for `want` shows up, or the deadline passes.
///
/// The op is watched so the engine's per-tick drain routes its completion into
/// the retained set instead of discarding it; `drain_fresh` + `defer` lets a
/// standalone waiter make progress without stealing other consumers' work.
pub(crate) async fn await_op(
    reactor: &Reactor,
    want: OpId,
    deadline: Instant,
) -> io::Result<Completion> {
    reactor.watch_op(want);
    let _guard = WatchGuard { reactor, op: want };
    loop {
        if let Some(c) = reactor.take_completion(want) {
            return Ok(c);
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "rt-http fetch: operation timed out",
            ));
        };
        reactor.wait_watched(&[want], remaining).await?;
    }
}

struct WatchGuard<'a> {
    reactor: &'a Reactor,
    op: OpId,
}

impl Drop for WatchGuard<'_> {
    fn drop(&mut self) {
        self.reactor.unwatch_op(self.op);
    }
}

/// A send that never CQEs (for example against a zero-window peer) must not pin
/// the connection past its request budget.
pub(crate) fn send_timeout() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "rt-http fetch: send timed out")
}
