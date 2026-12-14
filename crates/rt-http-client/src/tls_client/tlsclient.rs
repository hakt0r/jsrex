use super::*;

impl TlsClient {
    pub(crate) fn new(
        reactor: Arc<Reactor>,
        fd: i32,
        recv_op: OpId,
        tls: TlsConn,
        tx: SlotArena,
    ) -> Self {
        Self {
            owner: ConnectionOwner::new(&reactor, fd, recv_op),
            tls,
            cipher: VecDeque::new(),
            cipher_off: 0,
            tx: Some(tx),
            eof: false,
            starved: false,
        }
    }

    pub(crate) fn park(&mut self) {
        self.tx = None;
    }

    pub(crate) fn resume(&mut self, reactor: &Arc<Reactor>) -> io::Result<()> {
        if self.tx.is_none() {
            self.tx = Some(SlotArena::new(
                Arc::clone(reactor),
                arena::TX_SLOT,
                CLIENT_TX_COUNT,
            )?);
        }
        Ok(())
    }
    /// Perform an HTTP/1.1 exchange over an already-handshaken connection.
    pub(crate) async fn run_h1(
        &mut self,
        request: &FetchRequest,
        url: &Url,
        plain: &SlotArena,
        rx_slot: u32,
        deadline: Instant,
    ) -> io::Result<FetchedResponse> {
        self.send_h1(request, url, deadline).await?;
        self.recv_response(deadline, plain, rx_slot).await
    }

    /// Send an HTTP/1.1 request. A streamed body is re-framed as chunked and
    /// pumped from its upload queue, so the producer sees backpressure instead
    /// of the transport buffering the body.
    pub(crate) async fn send_h1(
        &mut self,
        request: &FetchRequest,
        url: &Url,
        deadline: Instant,
    ) -> io::Result<()> {
        let Some(id) = request.body_stream else {
            let mut head = serialize_head(request, url, false);
            if head.len() + request.body.len() <= ZERO_COPY_BODY_MAX {
                head.extend_from_slice(&request.body);
                return self.write_all(&head, deadline).await;
            }
            return self.write_parts(&[&head, &request.body], deadline).await;
        };
        let sent = self.send_streamed(request, url, id, deadline).await;
        if sent.is_err() {
            upload::cancel_upload(id);
        }
        sent
    }

    pub(crate) async fn send_streamed(
        &mut self,
        request: &FetchRequest,
        url: &Url,
        id: u32,
        deadline: Instant,
    ) -> io::Result<()> {
        self.write_all(&serialize_head(request, url, true), deadline)
            .await?;
        while let Some(bytes) = upload::next_upload(id, deadline).await? {
            self.write_all(&chunk_frame(&bytes), deadline).await?;
        }
        self.write_all(b"0\r\n\r\n", deadline).await
    }

    pub(crate) async fn handshake(&mut self, deadline: Instant) -> io::Result<()> {
        loop {
            self.flush(deadline).await?;
            if !self.tls.is_handshaking() {
                return Ok(());
            }
            self.pump(deadline).await?;
        }
    }

    pub(crate) async fn write_all(&mut self, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        self.write_parts(&[bytes], deadline).await
    }

    /// Write several plaintext slices and flush once.
    pub(crate) async fn write_parts(
        &mut self,
        parts: &[&[u8]],
        deadline: Instant,
    ) -> io::Result<()> {
        for part in parts {
            self.write_part(part, deadline).await?;
        }
        self.flush(deadline).await
    }

    pub(crate) async fn write_part(&mut self, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        let mut off = 0;
        while off < bytes.len() {
            match self.tls.write(&bytes[off..]) {
                Ok(0) => {
                    if !self.tls.wants_write() {
                        return Err(io::Error::new(
                            io::ErrorKind::WriteZero,
                            "rt-http fetch: rustls accepted no plaintext",
                        ));
                    }
                    self.flush(deadline).await?;
                }
                Ok(n) => off += n,
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.flush(deadline).await?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Encrypt pending plaintext and send every record from the transmit arena.
    pub(crate) async fn flush(&mut self, deadline: Instant) -> io::Result<()> {
        while self.tls.wants_write() {
            let mut out = CipherOut::new(self.tx.as_ref().ok_or_else(parked)?, 0, 0);
            let n = match self.tls.write_tls(&mut out) {
                Ok(n) => n,
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => 0,
                Err(e) => return Err(e),
            };
            let len = out.offset;
            if len > 0 {
                self.send_slot(0, len, deadline).await?;
            }
            if n == 0 {
                break;
            }
        }
        Ok(())
    }

    pub(crate) async fn send_slot(&mut self, slot: u32, len: usize, deadline: Instant) -> io::Result<()> {
        let mut sent = 0usize;
        while sent < len {
            let buf = self
                .tx
                .as_ref()
                .ok_or_else(parked)?
                .buf_ref(slot, sent, len - sent);
            let reactor = self.owner.reactor()?;
            let op = reactor.submit(Op::Send {
                fd: FdRef::raw(self.owner.fd),
                buf,
            })?;
            self.owner.set_send(Some(op));
            let c = match await_op(&reactor, op, deadline).await {
                Ok(c) => c,
                Err(e) => return Err(e),
            };
            self.owner.set_send(None);
            if c.result <= 0 {
                return Err(if c.result < 0 {
                    io::Error::from_raw_os_error(-c.result)
                } else {
                    io::Error::new(
                        io::ErrorKind::WriteZero,
                        "rt-http fetch: peer closed while sending",
                    )
                });
            }
            sent += c.result as usize;
        }
        Ok(())
    }

    /// Wait for ciphertext, feed it to rustls, and return once the handshake
    /// completes (or the transport closes).
    pub(crate) async fn pump(&mut self, deadline: Instant) -> io::Result<()> {
        let reactor = self.owner.reactor()?;
        loop {
            self.collect_recv();
            self.feed()?;
            if self.tls.wants_write() {
                self.flush(deadline).await?;
            }
            if !self.tls.is_handshaking() {
                return Ok(());
            }
            if self.eof {
                // A closed transport cannot complete a handshake. Returning `Ok`
                // here would spin `handshake` forever: `eof` stays set and
                // `is_handshaking` stays true, so no await makes progress.
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "rt-http fetch: peer closed during the TLS handshake",
                ));
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "rt-http fetch: TLS handshake timed out",
                ));
            }
            let remaining = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));
            reactor
                .wait_watched(&[self.owner.recv_op], remaining)
                .await?;
        }
    }

    /// Take this connection's watched recv completions into the cipher queue.
    /// Returns whether it made progress (new ciphertext or a re-arm attempt).
    pub(crate) fn collect_recv(&mut self) -> bool {
        let Ok(reactor) = self.owner.reactor() else {
            return false;
        };
        if self.starved {
            match reactor.submit(Op::Recv {
                fd: FdRef::raw(self.owner.fd),
            }) {
                Ok(op) => {
                    self.owner.recv_op = op;
                    self.owner.watch_recv();
                    self.starved = false;
                }
                Err(_) => return false,
            }
        }
        self.owner.watch_recv();
        let mut progressed = false;
        for pass in 0..2 {
            let (mut got, mut eof, mut enobufs, mut ended) = (false, false, false, false);
            while let Some(c) = reactor.take_completion(self.owner.recv_op) {
                if c.result > 0 {
                    got = true;
                    ended |= !c.more();
                } else if c.result == -libc::ENOBUFS {
                    enobufs = true;
                } else {
                    eof = true;
                }
            }
            if got {
                let refs = reactor.take_refs(self.owner.recv_op);
                self.cipher.extend(refs);
            }
            if enobufs {
                // The ring is dry. Leave the op unarmed; the next call re-arms
                // it after the caller has waited, so a dry ring cannot spin.
                self.starved = true;
                reactor.unwatch_op(self.owner.recv_op);
            } else if ended && self.owner.rearm_recv(&reactor).is_err() {
                return false;
            }
            if pass == 0 {
                route_fresh(&reactor);
            }
            self.eof |= eof;
            progressed |= got || enobufs || eof;
            if !got && !enobufs && !eof {
                break;
            }
        }
        progressed
    }

    /// Take watched recv completions into the ciphertext queue and the in-flight
    /// h2 send's completion into `inflight`.
    pub(crate) fn route_completions(&mut self, inflight: &mut Option<Inflight>) -> io::Result<()> {
        let reactor = self.owner.reactor()?;
        if self.starved {
            self.owner.recv_op = reactor.submit(Op::Recv {
                fd: FdRef::raw(self.owner.fd),
            })?;
            self.owner.watch_recv();
            self.starved = false;
        }
        self.owner.watch_recv();
        if let Some(inf) = inflight.as_ref() {
            reactor.watch_op(inf.op);
        }
        for pass in 0..2 {
            let (mut got, mut eof, mut enobufs, mut ended) = (false, false, false, false);
            while let Some(c) = reactor.take_completion(self.owner.recv_op) {
                if c.result > 0 {
                    got = true;
                    ended |= !c.more();
                } else if c.result == -libc::ENOBUFS {
                    enobufs = true;
                } else {
                    eof = true;
                }
            }
            if got {
                let refs = reactor.take_refs(self.owner.recv_op);
                self.cipher.extend(refs);
            }
            if enobufs {
                self.starved = true;
                reactor.unwatch_op(self.owner.recv_op);
            } else if ended {
                self.owner.rearm_recv(&reactor)?;
            }
            let sent_done = take_send_completions(self, inflight)?;
            if pass == 0 {
                route_fresh(&reactor);
            }
            self.eof |= eof;
            if !got && !enobufs && !eof && !sent_done {
                break;
            }
        }
        Ok(())
    }

    /// Release any ciphertext refs still queued (teardown); `CipherIn::read`
    /// releases the ones it consumes, but trailing records would otherwise leak.
    pub(crate) fn release_cipher(&mut self) {
        match self.owner.reactor() {
            Ok(reactor) => {
                for r in self.cipher.drain(..) {
                    reactor.release(r);
                }
            }
            Err(_) => self.cipher.clear(),
        }
        self.cipher_off = 0;
    }

    /// Cancel the recv op, close the socket, and release queued ciphertext.
    /// Idempotent: safe after a manual close and from `Drop`.
    pub(crate) fn close(&mut self) {
        self.owner.close();
        self.release_cipher();
    }

    pub(crate) fn close_with(&mut self, send: Option<OpId>) {
        self.owner.close_with(send);
        self.release_cipher();
    }
}


impl Drop for TlsClient {
    /// An aborted handshake or fetch drops this client with its recv op armed and
    /// ciphertext refs still held. Without this cleanup those arena buffers never
    /// return to the provided-buffer ring, and every later recv fails `-ENOBUFS`.
    fn drop(&mut self) {
        self.close();
    }
}
