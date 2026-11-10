use std::io;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use rt_ring::{BufRef, Completion, FdRef, Op, OpId, Reactor};

use rt_net_common::arena::TxArena;
use rt_net_common::http::{parse_response, Cursor, Headers, Version};
use rt_net_common::sys;
use rt_net_common::url::Url;

use super::upload;
use super::{FetchRequest, FetchedBody, FetchedResponse};

/// Try each resolved address in order, returning the first connected fd.
pub(crate) async fn connect_any(
    reactor: &Reactor,
    addrs: &[SocketAddr],
    deadline: Instant,
) -> io::Result<i32> {
    let mut last = io::Error::new(
        io::ErrorKind::NotFound,
        "rt-net fetch: no addresses to connect",
    );
    for &addr in addrs {
        match connect_one(reactor, addr, deadline).await {
            Ok(fd) => return Ok(fd),
            Err(error) => last = error,
        }
    }
    Err(last)
}

async fn connect_one(reactor: &Reactor, addr: SocketAddr, deadline: Instant) -> io::Result<i32> {
    let fd = sys::tcp_socket(addr)?;
    match connect(reactor, fd, addr, deadline).await {
        Ok(()) => Ok(fd),
        Err(error) => {
            sys::close(fd);
            Err(error)
        }
    }
}

async fn connect(
    reactor: &Reactor,
    fd: i32,
    addr: SocketAddr,
    deadline: Instant,
) -> io::Result<()> {
    let op = reactor.submit_watched(Op::Connect {
        fd: FdRef::raw(fd),
        addr: sys::tcp_sockaddr(addr),
    })?;
    let c = await_op(reactor, op, deadline).await?;
    if c.result == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(-c.result))
    }
}

/// Serialize and send the request from a transmit arena slot.
pub(crate) async fn send_request(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<()> {
    match request.body_stream {
        Some(id) => send_streamed(reactor, tx, fd, request, url, deadline, id).await,
        None => send_buffered(reactor, tx, fd, request, url, deadline).await,
    }
}

async fn send_buffered(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<()> {
    let head = request.body.len()
        + request
            .headers
            .iter()
            .map(|(name, value)| name.len() + value.len() + 4)
            .sum::<usize>()
        + 256;
    if head <= tx.slot_size() {
        return send_one_slot(reactor, tx, fd, request, url, deadline).await;
    }
    let mut bytes = Vec::with_capacity(head);
    serialize_request(request, url, &mut bytes);
    send_spans(reactor, tx, fd, &bytes, deadline).await
}

async fn send_streamed(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
    id: u32,
) -> io::Result<()> {
    let mut head = Vec::with_capacity(256);
    serialize_head(request, url, &mut head, true);
    send_spans(reactor, tx, fd, &head, deadline).await?;
    while let Some(bytes) = next_upload(id, deadline).await? {
        send_spans(reactor, tx, fd, &chunk_frame(&bytes), deadline).await?;
    }
    send_spans(reactor, tx, fd, b"0\r\n\r\n", deadline).await
}

async fn next_upload(id: u32, deadline: Instant) -> io::Result<Option<Vec<u8>>> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let wait = std::future::poll_fn(|cx| upload::poll_upload(id, cx));
    match tokio::time::timeout(remaining, wait).await {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "rt-net fetch: upload timed out",
        )),
    }
}

fn chunk_frame(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 16);
    out.extend_from_slice(format!("{:x}\r\n", bytes.len()).as_bytes());
    out.extend_from_slice(bytes);
    out.extend_from_slice(b"\r\n");
    out
}

async fn send_one_slot(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<()> {
    let slot = alloc_slot(tx)?;
    let written = {
        let off = tx.slot_offset(slot);
        let slice = tx.slice_mut(off, tx.slot_size());
        let mut w = Cursor::new(slice);
        serialize_request(request, url, &mut w);
        w.len()
    };
    let result = send_slot(reactor, tx, fd, slot, written, deadline).await;
    tx.free(slot);
    result
}

async fn send_spans(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    for chunk in bytes.chunks(tx.slot_size()) {
        let slot = alloc_slot(tx)?;
        let off = tx.slot_offset(slot);
        tx.slice_mut(off, chunk.len()).copy_from_slice(chunk);
        let result = send_slot(reactor, tx, fd, slot, chunk.len(), deadline).await;
        tx.free(slot);
        result?;
    }
    Ok(())
}

fn alloc_slot(tx: &mut TxArena) -> io::Result<u32> {
    tx.alloc().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "rt-net fetch: transmit arena exhausted",
        )
    })
}

async fn send_slot(
    reactor: &Reactor,
    tx: &TxArena,
    fd: i32,
    slot: u32,
    written: usize,
    deadline: Instant,
) -> io::Result<()> {
    let mut sent = 0usize;
    while sent < written {
        let buf = tx.buf_ref(slot, sent, written - sent);
        let send = reactor.submit_watched(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        })?;
        let completion = await_op(reactor, send, deadline).await?;
        if completion.result <= 0 {
            return Err(if completion.result < 0 {
                io::Error::from_raw_os_error(-completion.result)
            } else {
                io::Error::new(
                    io::ErrorKind::WriteZero,
                    "rt-net fetch: peer closed while sending",
                )
            });
        }
        sent += completion.result as usize;
    }
    Ok(())
}

/// Read the response, preferring the zero-copy single-slot path.
pub(crate) async fn recv_response(
    reactor: &Reactor,
    recv_op: OpId,
    deadline: Instant,
) -> io::Result<FetchedResponse> {
    // Watch the receive: concurrent requests each drain the ring, and a drain
    // routes a *watched* op's completion to the owner's retained set instead of
    // handing it to whoever drained. Without this, one request's drain drops
    // another's data and the peer-visible request stalls until its deadline.
    reactor.watch_op(recv_op);
    let _guard = WatchGuard {
        reactor,
        op: recv_op,
    };
    let mut out: Vec<Completion> = Vec::new();
    let mut scratch: Vec<Completion> = Vec::new();
    let mut eof = false;
    let mut staged: Option<Vec<u8>> = None;

    loop {
        out.clear();
        while let Some(completion) = reactor.take_completion(recv_op) {
            out.push(completion);
        }
        for c in &out {
            if c.result <= 0 {
                eof = true;
                continue;
            }

            let refs = reactor.take_refs(recv_op);
            for i in 0..refs.len() {
                let r = refs[i];

                if let Some(buf) = staged.as_mut() {
                    {
                        let arena = reactor.arena(r.arena);
                        buf.extend_from_slice(
                            &arena[r.offset as usize..(r.offset as usize + r.len as usize)],
                        );
                    }
                    reactor.release(r);
                    continue;
                }

                let parsed = {
                    let arena = reactor.arena(r.arena);
                    let bytes = &arena[r.offset as usize..(r.offset as usize + r.len as usize)];
                    parse_slot(bytes, false)
                };
                match parsed {
                    Ok(Some((head, slot))) => {
                        // Release any refs we are not keeping.
                        for extra in &refs[i + 1..] {
                            reactor.release(*extra);
                        }
                        let body = match slot {
                            SlotBody::Empty => {
                                reactor.release(r);
                                FetchedBody::Owned(Vec::new())
                            }
                            SlotBody::Arena { within, len } => FetchedBody::Arena(vec![BufRef {
                                arena: r.arena,
                                offset: r.offset + within,
                                len,
                            }]),
                            SlotBody::Owned(bytes) => {
                                reactor.release(r);
                                FetchedBody::Owned(bytes)
                            }
                        };
                        return Ok(head.into_response(body));
                    }
                    Ok(None) => {
                        let mut buf = Vec::new();
                        {
                            let arena = reactor.arena(r.arena);
                            buf.extend_from_slice(
                                &arena[r.offset as usize..(r.offset as usize + r.len as usize)],
                            );
                        }
                        reactor.release(r);
                        staged = Some(buf);
                    }
                    Err(e) => {
                        reactor.release(r);
                        return Err(io::Error::new(io::ErrorKind::InvalidData, e.to_string()));
                    }
                }
            }
        }

        if let Some(buf) = staged.as_ref() {
            match parse_slot(buf, eof) {
                Ok(Some((head, slot))) => {
                    let body = match slot {
                        SlotBody::Owned(bytes) => FetchedBody::Owned(bytes),
                        SlotBody::Empty => FetchedBody::Owned(Vec::new()),
                        SlotBody::Arena { within, len } => FetchedBody::Owned(
                            buf[within as usize..(within + len) as usize].to_vec(),
                        ),
                    };
                    return Ok(head.into_response(body));
                }
                Ok(None) => {}
                Err(e) => {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, e.to_string()));
                }
            }
        }

        if eof {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "rt-net fetch: connection closed before a complete response",
            ));
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "rt-net fetch: response timed out",
            ));
        }
        reactor.wait(Duration::from_millis(50)).await?;
        scratch.clear();
        reactor.drain_fresh(&mut scratch);
        reactor.defer(std::mem::take(&mut scratch));
    }
}

/// A response head with owned metadata (copied bytes are header *metadata*, not
/// payload).
struct FetchedHead {
    status: u16,
    reason: String,
    version: Version,
    headers: Headers,
}

impl FetchedHead {
    fn into_response(self, body: FetchedBody) -> FetchedResponse {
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
const TERMINATOR: &[u8] = b"0\r\n\r\n";

enum SlotBody {
    Empty,
    Arena { within: u32, len: u32 },
    Owned(Vec<u8>),
}

/// Parse a response out of `bytes`, returning the owned head plus where the body is: an offset into the buffer for the
/// zero-copy paths, or decoded bytes when the body arrived chunk-framed.
fn parse_slot(
    bytes: &[u8],
    eof: bool,
) -> Result<Option<(FetchedHead, SlotBody)>, rt_net_common::http::ParseError> {
    let Some((view, _used)) = parse_response(bytes, eof)? else {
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
    if view.chunked {
        // Decoding is proportional to what has arrived, and this is called once per receive slot: wait for the
        // terminating chunk so a large body is not re-decoded on every read.
        if !eof && !view.body.ends_with(TERMINATOR) {
            return Ok(None);
        }
        let decoded = decode_chunked(view.body)?;
        return match decoded {
            Some(body) => Ok(Some((head, SlotBody::Owned(body)))),
            None if eof => Err(rt_net_common::http::ParseError::Malformed(
                "chunked body ended before the terminating chunk".into(),
            )),
            None => Ok(None),
        };
    }
    let body = if view.body.is_empty() {
        SlotBody::Empty
    } else {
        SlotBody::Arena {
            within: within as u32,
            len: view.body.len() as u32,
        }
    };
    Ok(Some((head, body)))
}

/// Decode a complete chunked body, or `None` when the terminating chunk has not arrived yet.
fn decode_chunked(bytes: &[u8]) -> Result<Option<Vec<u8>>, rt_net_common::http::ParseError> {
    use super::chunk::ChunkedDecoder;
    let mut decoder = ChunkedDecoder::new();
    decoder.push(bytes);
    let (body, done) = decoder
        .take()
        .map_err(|error| rt_net_common::http::ParseError::Malformed(error.to_string()))?;
    Ok(if done { Some(body) } else { None })
}

/// Serialize `request` as an origin-form HTTP/1.1 request into `out`.
trait Sink {
    fn put(&mut self, bytes: &[u8]);
    fn put_uint(&mut self, n: u64);
}

impl Sink for Cursor<'_> {
    fn put(&mut self, bytes: &[u8]) {
        Cursor::put(self, bytes);
    }

    fn put_uint(&mut self, n: u64) {
        Cursor::put_uint(self, n);
    }
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }

    fn put_uint(&mut self, n: u64) {
        self.extend_from_slice(n.to_string().as_bytes());
    }
}

fn serialize_request<S: Sink>(request: &FetchRequest, url: &Url, w: &mut S) {
    serialize_head(request, url, w, false);
    w.put(&request.body);
}

fn serialize_head<S: Sink>(request: &FetchRequest, url: &Url, w: &mut S, streamed: bool) {
    w.put(request.method.as_str().as_bytes());
    w.put(b" ");
    w.put(url.request_target().as_bytes());
    w.put(b" HTTP/1.1\r\n");
    if !request.headers.contains("host") {
        w.put(b"Host: ");
        w.put(url.host_header().as_bytes());
        w.put(b"\r\n");
    }
    for (name, value) in request.headers.iter() {
        if streamed && is_framing_header(name) {
            continue;
        }
        w.put(name.as_bytes());
        w.put(b": ");
        w.put(value);
        w.put(b"\r\n");
    }
    if streamed {
        w.put(b"Transfer-Encoding: chunked\r\n");
    } else if !request.body.is_empty() && !request.headers.contains("content-length") {
        w.put(b"Content-Length: ");
        w.put_uint(request.body.len() as u64);
        w.put(b"\r\n");
    }
    if !request.headers.contains("connection") {
        w.put(b"Connection: close\r\n");
    }
    w.put(b"\r\n");
}

fn is_framing_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("content-length") || name.eq_ignore_ascii_case("transfer-encoding")
}

/// Wait until the completion for `want` arrives, or the deadline passes.
///
/// The op is *watched*, not consumed: whichever drain runs (the tick, or this
/// future when no loop is running) parks its completion and wakes the watcher.
/// No polling interval.
pub(crate) async fn await_op(
    reactor: &Reactor,
    want: OpId,
    deadline: Instant,
) -> io::Result<Completion> {
    reactor.watch_op(want);
    let _guard = WatchGuard { reactor, op: want };
    let mut scratch: Vec<Completion> = Vec::new();
    loop {
        if let Some(completion) = reactor.take_completion(want) {
            return Ok(completion);
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return timed_out();
        };
        reactor.wait(remaining).await?;
        reactor.drain_fresh(&mut scratch);
        reactor.defer(std::mem::take(&mut scratch));
    }
}

fn timed_out() -> io::Result<Completion> {
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "rt-net fetch: operation timed out",
    ))
}

/// Stops watching an op on every exit path.
struct WatchGuard<'a> {
    reactor: &'a Reactor,
    op: OpId,
}

impl Drop for WatchGuard<'_> {
    fn drop(&mut self) {
        self.reactor.unwatch_op(self.op);
    }
}
