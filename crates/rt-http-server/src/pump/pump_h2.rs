use super::*;

impl Server {
    /// Drive the HTTP/2 connection: read decrypted plaintext into the arena slot,
    /// parse frames in place (a single-frame request body becomes a zero-copy
    /// arena ref), stage completed requests, and write queued frames.
    pub(crate) fn pump_h2(&mut self, conn: &mut Conn, report: &mut TickReport) -> io::Result<()> {
        let slot = conn.rx_slot;
        let failed = self.feed_h2(conn, slot, report)?;
        let (out, closed) = {
            let Some(state) = conn.h2.as_mut() else {
                return Ok(());
            };
            let out = state.conn.take_out();
            let closed = state.conn.is_closed();
            for rr in state.conn.take_ready() {
                let (body, lease) = stage_body(&self.plain, &self.reactor, slot, rr.body);
                self.pending.push(StagedRequest {
                    conn: conn.id,
                    raw_head: None,
                    head_len: 0,
                    head_slot: None,
                    url: rr.target,
                    method: rr.method,
                    headers: rr.headers,
                    is_head: false,
                    trailers: rr.trailers,
                    body,
                    body_stream: None,
                    keep_alive: true,
                    h2: true,
                    lease,
                });
                self.pending_conns.push(conn.id);
                self.pending_stream.push(Some(rr.id));
                conn.requests += 1;
                report.requests += 1;
            }
            for ev in state.conn.take_events() {
                match ev {
                    rt_http_common::http2::RequestEvent::Head(rr) => {
                        let id = self.open_request_stream(conn.id, Some(rr.id), 0);
                        self.pending.push(StagedRequest {
                            conn: conn.id,
                            raw_head: None,
                            head_len: 0,
                            head_slot: None,
                            url: rr.target,
                            method: rr.method,
                            headers: rr.headers,
                            is_head: false,
                            trailers: Vec::new(),
                            body: BodySource::Empty,
                            body_stream: Some(id),
                            keep_alive: true,
                            h2: true,
                            lease: None,
                        });
                        self.pending_conns.push(conn.id);
                        self.pending_stream.push(Some(rr.id));
                        conn.requests += 1;
                        report.requests += 1;
                    }
                    rt_http_common::http2::RequestEvent::Data { id, data } => {
                        if let Some(native) = self.request_stream_for_h2(conn.id, id) {
                            self.push_request_body(native, &data, false);
                        }
                    }
                    rt_http_common::http2::RequestEvent::End { id } => {
                        if let Some(native) = self.request_stream_for_h2(conn.id, id) {
                            self.push_request_body(native, &[], true);
                        }
                    }
                    rt_http_common::http2::RequestEvent::Cancel { id } => {
                        if let Some(native) = self.request_stream_for_h2(conn.id, id) {
                            self.request_cancel(native);
                        }
                    }
                }
            }
            (out, closed)
        };

        if closed || failed {
            conn.close_after_flush = true;
        }
        if !out.is_empty() {
            write_plaintext(conn, &out)?;
            self.mark_output(conn);
        }
        Ok(())
    }
    /// Feed every plaintext chunk already buffered for `conn` into its HTTP/2
    /// state machine. The first chunk is parsed in the arena slot (a body that
    /// ends there stays zero-copy); later chunks use a scratch buffer so they
    /// cannot overwrite a staged body that still points into the slot. Reading
    /// once per tick would process a single small write and stall a multiplexed
    /// connection until the next wakeup.
    pub(crate) fn feed_h2(&mut self, conn: &mut Conn, slot: u32, report: &mut TickReport) -> io::Result<bool> {
        let mut scratch = std::mem::take(&mut conn.inbuf);
        if scratch.len() < rt_http_common::arena::PLAIN_SLOT {
            scratch.resize(rt_http_common::arena::PLAIN_SLOT, 0);
        }
        let mut first = true;
        let result = loop {
            let read = if first {
                let buf = self.plain.slot_mut(slot);
                self.read_plain(conn, buf)?
            } else {
                self.read_plain(conn, &mut scratch)?
            };
            if read == 0 {
                break Ok(false);
            }
            let Some(state) = conn.h2.as_mut() else {
                break Ok(false);
            };
            let parsed = if first {
                let buf = self.plain.slot_mut(slot);
                state.conn.feed(&buf[..read], true)
            } else {
                state.conn.feed(&scratch[..read], false)
            };
            first = false;
            if parsed.is_err() {
                state.conn.goaway(rt_http_common::http2::PROTOCOL_ERROR);
                report.errors += 1;
                break Ok(true);
            }
        };
        conn.inbuf = scratch;
        result
    }
    /// Write every HTTP/2 connection's queued frames to its transport. Called
    /// after responses/frames are queued.
    pub(crate) fn flush_h2_output(&mut self, report: &mut TickReport) {
        if !self.h2_active {
            return;
        }
        let mut failed = Vec::new();
        {
            let Server { conns, flushq, .. } = self;
            for (cid, conn) in conns.iter_mut() {
                let out = conn
                    .h2
                    .as_mut()
                    .map(|s| s.conn.take_out())
                    .unwrap_or_default();
                if out.is_empty() {
                    continue;
                }
                if write_plaintext(conn, &out).is_err() {
                    failed.push(*cid);
                    continue;
                }
                super::super::note_output(flushq, conn);
            }
        }
        for cid in failed {
            self.fail_conn(cid, report);
        }
    }
}

/// Turn the latest ciphertext into plaintext. A malformed record fails here.
pub(crate) fn decrypt(conn: &mut Conn) -> bool {
    match conn.tls.as_mut() {
        Some(tls) => tls.process_new_packets().is_ok(),
        None => true,
    }
}


pub(crate) fn choose_alpn(conn: &mut Conn) {
    let alpn = match conn.tls.as_ref().and_then(|tls| tls.alpn_protocol()) {
        Some(p) if p == ALPN_H2 => Alpn::H2,
        _ => Alpn::Http1,
    };
    conn.alpn = Some(alpn);
    if alpn == Alpn::H2 {
        begin_h2(conn, true);
    }
}


/// Start the HTTP/2 state machine on `conn`. `strip_preface` is `true` on the
/// TLS path (the client preface arrives in the plaintext stream); for h2c the
/// sniffer already validated and dropped it.
pub(crate) fn begin_h2(conn: &mut Conn, strip_preface: bool) {
    conn.h2 = Some(H2State {
        conn: H2Server::new(strip_preface),
    });
}


/// Turn a staged HTTP/2 body into a [`BodySource`]: a `Range` becomes a
/// zero-copy arena ref (acquired so JS can view it), anything else a copy.
pub(crate) fn stage_body(
    plain: &rt_http_common::arena::SlotArena,
    reactor: &Arc<rt_ring::Reactor>,
    slot: u32,
    body: Body,
) -> (BodySource, Option<BodyLease>) {
    match body {
        Body::Empty => (BodySource::Empty, None),
        Body::Range { off, len } => {
            let buf = plain.buf_ref(slot, off, len);
            reactor.acquire(buf);
            let lease = BodyLease::new(Arc::clone(reactor), buf);
            (BodySource::Ref(buf), Some(lease))
        }
        Body::Owned(bytes) => (BodySource::Owned(bytes), None),
    }
}


/// Classify accumulated cleartext bytes against the HTTP/2 preface: `None` while
/// they are still a strict prefix, otherwise the selected protocol.
pub(crate) fn classify(bytes: &[u8]) -> Option<Alpn> {
    let n = bytes.len().min(H2_PREFACE.len());
    if bytes[..n] != H2_PREFACE[..n] {
        return Some(Alpn::Http1);
    }
    if bytes.len() >= H2_PREFACE.len() {
        return Some(Alpn::H2);
    }
    None
}
