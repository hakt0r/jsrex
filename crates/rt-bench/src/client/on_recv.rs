use super::*;

impl Client {
    pub(crate) fn on_recv(&mut self, idx: usize, cmp: Completion) {
        if cmp.result < 0 {
            // The multishot recv terminated; a new op replaces this one.
            self.conns[idx].recv_op = None;
            self.ops.remove(&cmp.op);
            if std::env::var_os("LG_DEBUG").is_some() {
                eprintln!("rt-bench: conn {idx} recv error {}", cmp.result);
            }
            if cmp.result == -ENOBUFS {
                self.arm_recv(idx);
            } else {
                self.fail();
                self.conns[idx].closed = true;
            }
            return;
        }
        if cmp.result == 0 {
            // EOF: the peer closed; the recv op is finished.
            self.conns[idx].recv_op = None;
            self.ops.remove(&cmp.op);
            self.conns[idx].closed = true;
            return;
        }
        quickack(self.conns[idx].fd);
        let got = if self.conns[idx].ktls {
            self.count_slot(idx, cmp.result as usize)
        } else if self.conns[idx].tls.is_some() {
            self.count_tls(idx, cmp.op)
        } else {
            self.count_refs(idx, cmp.op)
        };
        if self.conns[idx].ktls {
            self.conns[idx].recv_op = None;
            self.ops.remove(&cmp.op);
            self.arm_recv(idx);
        }
        if got > 0 {
            self.conns[idx].answered += got;
            self.cfg.reqs.fetch_add(got, Ordering::Relaxed);
            self.record_latency(idx);
            self.maybe_send(idx);
        }
    }
    /// kTLS delivers plaintext into the connection's fixed receive slot.
    pub(crate) fn count_slot(&mut self, idx: usize, len: usize) -> u64 {
        let base = self.conns[idx].rx_slot as usize * RX_SLOT;
        let arena = self.reactor.arena(self.rx);
        let end = (base + len).min(arena.len());
        if end <= base {
            return 0;
        }
        let bytes = &arena[base..end];
        scan_into(&mut self.conns[idx], bytes)
    }
    /// Ciphertext from a multishot read, decrypted by this connection's rustls.
    pub(crate) fn count_tls(&mut self, idx: usize, op: OpId) -> u64 {
        let mut refs = std::mem::take(&mut self.refs);
        refs.clear();
        self.reactor.take_refs_into(op, &mut refs);
        let mut got = 0u64;
        let mut broken = false;
        let mut chunks = std::mem::take(&mut self.plain_scratch);
        chunks.clear();
        for r in refs.drain(..) {
            let arena = self.reactor.arena(r.arena);
            let a = r.offset as usize;
            let b = a + r.len as usize;
            if b <= arena.len() {
                let bytes = &arena[a..b];
                let mut reader = bytes;
                if let Some(conn) = self.conns[idx].tls.as_deref_mut() {
                    while !reader.is_empty() {
                        match conn.read_tls(&mut reader) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(_) => {
                                broken = true;
                                break;
                            }
                        }
                        if conn.process_new_packets().is_err() {
                            broken = true;
                            break;
                        }
                    }
                    let mut buf = [0u8; 4_096];
                    while let Ok(n) = conn.reader().read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        chunks.extend_from_slice(&buf[..n]);
                    }
                }
            }
            self.reactor.release(r);
        }
        self.refs = refs;
        if broken {
            self.conns[idx].closed = true;
        }
        if !chunks.is_empty() {
            got += scan_into(&mut self.conns[idx], &chunks);
        }
        self.plain_scratch = chunks;
        got
    }
    pub(crate) fn count_refs(&mut self, idx: usize, op: OpId) -> u64 {
        let mut refs = std::mem::take(&mut self.refs);
        refs.clear();
        self.reactor.take_refs_into(op, &mut refs);
        let mut got = 0u64;
        for r in refs.drain(..) {
            let arena = self.reactor.arena(r.arena);
            let a = r.offset as usize;
            let b = a + r.len as usize;
            if b <= arena.len() {
                got += scan_into(&mut self.conns[idx], &arena[a..b]);
            }
            self.reactor.release(r);
        }
        self.refs = refs;
        got
    }
    pub(crate) fn arm_recv(&mut self, idx: usize) {
        let fd = self.conns[idx].fd;
        let op = if self.conns[idx].ktls {
            let buf = BufRef {
                arena: self.rx,
                offset: self.conns[idx].rx_slot * RX_SLOT as u32,
                len: RX_SLOT as u32,
            };
            self.reactor.submit_batched(Op::RecvOne {
                fd: FdRef::raw(fd),
                buf,
            })
        } else {
            self.reactor.submit_batched(Op::Recv { fd: FdRef::raw(fd) })
        };
        match op {
            Ok(op) => {
                self.conns[idx].recv_op = Some(op);
                self.ops.insert(op, idx);
            }
            Err(_) => {
                if std::env::var_os("LG_DEBUG").is_some() {
                    eprintln!("rt-bench: conn {idx} arm_recv failed");
                }
                self.fail();
                self.conns[idx].closed = true;
            }
        }
    }
    /// Keep `depth` requests in flight: write the missing ones into this
    /// connection's transmit slot and submit one `Send` for the batch.
    pub(crate) fn maybe_send(&mut self, idx: usize) {
        if self.conns[idx].closed || self.conns[idx].send_op.is_some() {
            return;
        }
        let outstanding = self.conns[idx].produced - self.conns[idx].answered;
        let max_want = if self.request.len() > TLS_CHUNK {
            1
        } else {
            self.tx_slot_size / self.request.len()
        };
        let want = (self.depth.saturating_sub(outstanding) as usize).min(max_want);
        if want == 0 {
            return;
        }
        let slot = self.conns[idx].tx_slot as usize;
        let req = self.request.len();
        let len = if let Some(conn) = self.conns[idx].tls.as_deref_mut() {
            let mut writer = SlotWriter {
                base: self.tx_base,
                offset: slot * self.tx_slot_size,
                cap: self.tx_slot_size,
                len: 0,
            };
            let mut written = 0usize;
            let mut off = 0usize;
            let total = want * req;
            while written < total {
                let take = (total - written).min(TLS_CHUNK).min(req - off);
                if let Err(error) = conn.writer().write_all(&self.request[off..off + take]) {
                    if std::env::var_os("LG_DEBUG").is_some() {
                        eprintln!("rt-bench: conn {idx} writer failed: {error}");
                    }
                    self.fail();
                    self.conns[idx].closed = true;
                    return;
                }
                off += take;
                if off == req {
                    off = 0;
                }
                written += take;
                while conn.wants_write() {
                    if let Err(error) = conn.write_tls(&mut writer) {
                        if std::env::var_os("LG_DEBUG").is_some() {
                            eprintln!(
                                "rt-bench: conn {idx} write_tls failed: {error} (len={})",
                                writer.len
                            );
                        }
                        self.fail();
                        self.conns[idx].closed = true;
                        return;
                    }
                }
            }
            writer.len
        } else {
            // SAFETY: this slot is exclusively this connection's and no send
            // reading it is in flight (checked above); `tx_mem` is sized
            // `count * tx_slot_size`.
            unsafe {
                let dst = self.tx_base.add(slot * self.tx_slot_size);
                for k in 0..want {
                    std::ptr::copy_nonoverlapping(self.request.as_ptr(), dst.add(k * req), req);
                }
            }
            want * req
        };
        if len == 0 {
            return;
        }
        self.conns[idx].send_len = len;
        self.conns[idx].sent = 0;
        let fd = self.conns[idx].fd;
        // The ref names the external arena; `offset` is added to its base, so the
        // per-connection slot offset is encoded here.
        let buf = BufRef {
            arena: self.tx,
            offset: (slot * self.tx_slot_size) as u32,
            len: len as u32,
        };
        let op = self.reactor.submit_batched(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        });
        self.conns[idx].produced += want as u64;
        if self.depth == 1 {
            self.conns[idx].sent_at = Some(Instant::now());
        }
        self.track_send(idx, op);
    }
    /// A short write: submit what the kernel has not taken yet.
    pub(crate) fn submit_remainder(&mut self, idx: usize) {
        let slot = self.conns[idx].tx_slot as usize;
        let sent = self.conns[idx].sent;
        let remaining = self.conns[idx].send_len - sent;
        let fd = self.conns[idx].fd;
        let buf = BufRef {
            arena: self.tx,
            offset: (slot * self.tx_slot_size + sent) as u32,
            len: remaining as u32,
        };
        let op = self.reactor.submit_batched(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        });
        self.track_send(idx, op);
    }
    /// A serial (depth 1) connection has exactly one request outstanding, so the
    /// send's timestamp is its round-trip start. Pipelined runs report no
    /// percentiles: a completion cannot be attributed to one request.
    pub(crate) fn record_latency(&mut self, idx: usize) {
        let Some(started) = self.conns[idx].sent_at.take() else {
            return;
        };
        let micros = started.elapsed().as_micros() as usize;
        self.lat_max = self.lat_max.max(micros as u64);
        let bucket = micros.min(LAT_BUCKETS - 1);
        self.lat[bucket] = self.lat[bucket].saturating_add(1);
    }
    pub(crate) fn track(&mut self, idx: usize, op: io::Result<OpId>) {
        match op {
            Ok(op) => {
                self.ops.insert(op, idx);
            }
            Err(e) => {
                eprintln!("rt-bench: submit failed: {e}");
                self.fail();
                self.conns[idx].closed = true;
                self.settled();
            }
        }
    }
    pub(crate) fn track_send(&mut self, idx: usize, op: io::Result<OpId>) {
        match op {
            Ok(op) => {
                self.conns[idx].send_op = Some(op);
                self.ops.insert(op, idx);
            }
            Err(e) => {
                eprintln!("rt-bench: send submit failed: {e}");
                self.fail();
                self.conns[idx].closed = true;
            }
        }
    }
    pub(crate) fn fail(&self) {
        self.cfg.errs.fetch_add(1, Ordering::Relaxed);
    }
}

impl Write for SlotWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let room = self.cap.saturating_sub(self.len);
        let n = room.min(buf.len());
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "rt-bench: tx slot full",
            ));
        }
        // SAFETY: `offset + len + n` stays inside this connection's slot, which
        // no `Send` is reading (the caller checked `send_op` is clear).
        unsafe {
            std::ptr::copy_nonoverlapping(buf.as_ptr(), self.base.add(self.offset + self.len), n);
        }
        self.len += n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}


/// Parse whole responses out of `bytes`, stitching across buffers when needed.
pub(crate) fn scan_into(c: &mut Conn, bytes: &[u8]) -> u64 {
    if c.leftover.is_empty() {
        let (n, used) = scan(bytes);
        if used < bytes.len() {
            c.leftover.extend_from_slice(&bytes[used..]);
        }
        n
    } else {
        c.leftover.extend_from_slice(bytes);
        let (n, used) = scan(&c.leftover);
        if used > 0 {
            c.leftover.drain(..used);
        }
        n
    }
}
