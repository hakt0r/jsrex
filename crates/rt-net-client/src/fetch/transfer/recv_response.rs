use super::*;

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
pub(crate) const TERMINATOR: &[u8] = b"0\r\n\r\n";


/// Parse a response out of `bytes`, returning the owned head plus where the body is: an offset into the buffer for the
/// zero-copy paths, or decoded bytes when the body arrived chunk-framed.
pub(crate) fn parse_slot(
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
pub(crate) fn decode_chunked(bytes: &[u8]) -> Result<Option<Vec<u8>>, rt_net_common::http::ParseError> {
    use super::super::chunk::ChunkedDecoder;
    let mut decoder = ChunkedDecoder::new();
    decoder.push(bytes);
    let (body, done) = decoder
        .take()
        .map_err(|error| rt_net_common::http::ParseError::Malformed(error.to_string()))?;
    Ok(if done { Some(body) } else { None })
}


/// Serialize `request` as an origin-form HTTP/1.1 request into `out`.
pub(crate) trait Sink {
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


pub(crate) fn serialize_request<S: Sink>(request: &FetchRequest, url: &Url, w: &mut S) {
    serialize_head(request, url, w, false);
    w.put(&request.body);
}


pub(crate) fn serialize_head<S: Sink>(request: &FetchRequest, url: &Url, w: &mut S, streamed: bool) {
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


pub(crate) fn is_framing_header(name: &str) -> bool {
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


pub(crate) fn timed_out() -> io::Result<Completion> {
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "rt-net fetch: operation timed out",
    ))
}


impl Drop for WatchGuard<'_> {
    fn drop(&mut self) {
        self.reactor.unwatch_op(self.op);
    }
}
