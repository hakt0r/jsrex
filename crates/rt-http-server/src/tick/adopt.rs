use super::*;

impl Server {
    pub(crate) fn adopt(&mut self, fd: RawFd, report: &mut TickReport) -> io::Result<()> {
        sys::set_nodelay(fd);
        let Some(rx_slot) = self.plain.alloc_growing(MAX_PLAIN_CHUNKS) else {
            sys::close(fd);
            return Ok(());
        };
        let Some(tx_slot) = self.tx.alloc_growing(MAX_TX_CHUNKS) else {
            self.plain.free(rx_slot);
            sys::close(fd);
            return Ok(());
        };
        let tls = match self
            .config
            .as_ref()
            .map(|c| TlsConn::server(Arc::clone(c), self.tls_buffer_limit, self.ktls))
        {
            None => None,
            Some(Ok(tls)) => Some(tls),
            Some(Err(_)) => {
                self.plain.free(rx_slot);
                self.tx.free(tx_slot);
                sys::close(fd);
                return Ok(());
            }
        };
        let recv_op = match self.reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
            Ok(op) => op,
            Err(_) => {
                self.plain.free(rx_slot);
                self.tx.free(tx_slot);
                sys::close(fd);
                return Ok(());
            }
        };

        let id = self.next_id;
        self.next_id += 1;
        let peer = sys::peer_addr(fd).ok();
        self.recv_index.insert(recv_op, id);
        self.armed_recv.insert(recv_op);
        self.conns.insert(
            id,
            Conn {
                id,
                fd,
                peer,
                tls,
                ktls_ready: false,
                ktls_wanted: false,
                ktls_arming: false,
                ktls: false,
                recv_armed: true,
                rx_mode: super::super::RxMode::Multishot,
                rx_want: super::super::RxMode::Multishot,
                rx_switching: false,
                rx_armed_one_shot: false,
                ktls_rx_slot: None,
                ktls_rx_len: 0,
                plain_drained: true,
                recv_op,
                cipher: VecDeque::new(),
                cipher_off: 0,
                rx_slot,
                tx_slot,
                tx_len: 0,
                inflight: None,
                inbuf: Vec::new(),
                head_pinned: false,
                needs_pump: false,
                dirty: false,
                queued: false,
                send_stall: None,
                read_closed: false,
                close_after_flush: false,
                requests: 0,
                sse: None,
                ws: None,
                alpn: None,
                h2: None,
                out: Vec::new(),
                out_off: 0,
                preface: Vec::new(),
                req_body: None,
                tunnel: None,
                file_send: None,
            },
        );
        self.count += 1;
        report.accepted += 1;
        Ok(())
    }
    /// Move a freshly completed read's ciphertext into the connection's queue,
    /// for the TLS pump to feed to rustls. A multishot completion carries its
    /// refs; a one-shot kTLS completion reports only how much it wrote into the
    /// connection's big slot.
    pub(crate) fn collect_recv(&mut self, cid: ConnId) {
        if let Some(conn) = self.conns.get_mut(&cid) {
            if conn.rx_armed_one_shot {
                let len = std::mem::take(&mut conn.ktls_rx_len);
                if len > 0 {
                    if let (Some(slot), Some(arena)) = (conn.ktls_rx_slot, self.ktls_rx.as_ref()) {
                        conn.cipher.push_back(arena.buf_ref(slot, 0, len));
                    }
                }
                return;
            }
        }
        let recv_op = match self.conns.get(&cid) {
            Some(c) => c.recv_op,
            None => return,
        };
        let mut refs = std::mem::take(&mut self.refs_scratch);
        refs.clear();
        self.reactor.take_refs_into(recv_op, &mut refs);
        if let Some(conn) = self.conns.get_mut(&cid) {
            for r in refs.drain(..) {
                conn.cipher.push_back(r);
            }
        } else {
            for r in refs.drain(..) {
                self.reactor.release(r);
            }
        }
        self.refs_scratch = refs;
    }
    /// Re-submit the multishot `Recv` for a connection terminated with `-ENOBUFS`.
    pub(crate) fn rearm_recv(&mut self, cid: ConnId) -> io::Result<()> {
        let deferred = match self.conns.get_mut(&cid) {
            Some(conn) if conn.ktls && conn.ktls_rx_slot.is_some() => {
                conn.recv_armed = false;
                true
            }
            Some(_) => false,
            None => return Ok(()),
        };
        if deferred {
            // A kTLS connection's read follows `rx_mode`; arm it after the pump,
            // so a one-shot buffer is never refilled before it is read.
            if !self.rx_rearm.contains(&cid) {
                self.rx_rearm.push(cid);
            }
            return Ok(());
        }
        let (fd, old) = match self.conns.get(&cid) {
            Some(c) => (c.fd, c.recv_op),
            None => return Ok(()),
        };
        let new_op = self.reactor.submit(Op::Recv { fd: FdRef::raw(fd) })?;
        self.armed_recv.remove(&old);
        self.armed_recv.insert(new_op);
        self.recv_index.remove(&old);
        self.recv_index.insert(new_op, cid);
        if let Some(conn) = self.conns.get_mut(&cid) {
            conn.recv_op = new_op;
            conn.recv_armed = true;
        }
        Ok(())
    }
    /// A snapshot of `(id, peer, requests, open)` for the current connections.
    pub fn connections(&self) -> Vec<(ConnId, Option<SocketAddr>, u64, bool)> {
        self.conns
            .values()
            .map(|c| (c.id, c.peer, c.requests, !c.read_closed))
            .collect()
    }
}

/// A connection in the kTLS arming phase has already cancelled its read, so
/// phase two can only run once rustls is drained. If rustls still needs
/// ciphertext (a partial record above the socket) there must be a read armed or
/// queued to deliver it; otherwise nothing can ever drain the connection and the
/// switch never completes. Assert that at the tick boundary where every re-arm
/// decision has been made.
#[cfg(debug_assertions)]
pub(crate) fn assert_ktls_switch_can_progress(server: &Server) {
    for conn in server.conns.values() {
        if !conn.ktls_arming || conn.recv_armed || conn.rx_switching {
            continue;
        }
        debug_assert!(
            super::super::ktls::drained(conn) || server.rx_rearm.contains(&conn.id),
            "rt-http: connection {} is arming kTLS but no read is queued for the ciphertext phase two needs",
            conn.id,
        );
    }
}
