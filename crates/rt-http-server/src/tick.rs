use std::collections::VecDeque;
use std::io;
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::Arc;

use rt_ring::{FdRef, Op};
use rt_signals::Signals;

use rt_http_common::arena::{MAX_PLAIN_CHUNKS, MAX_TX_CHUNKS};
use rt_http_common::sys;
use rt_http_common::tls::{CertIdentity, CertResolver, TlsConn};

use super::{Conn, ConnId, Server, TickReport, ENOBUFS};

impl Server {
    /// The bound address.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local
    }

    /// The native cell reporting the live connection count.
    pub fn connection_count_cell(&self) -> rt_signals::CellId {
        self.connection_cell
    }

    /// The current live connection count.
    pub fn connection_count(&self) -> u32 {
        self.count
    }

    /// Atomically swap the SNI identities. On any error (bad PEM, or a cert that
    /// does not cover a configured name) the current set keeps serving and the
    /// error is returned. Existing connections are unaffected; the **next**
    /// handshake sees the new set.
    pub fn reload_identities(&mut self, identities: &[CertIdentity]) -> io::Result<()> {
        let resolver = self.tls_resolver()?;
        resolver.reload(identities, self.default_spec.as_ref())?;
        self.identity_specs = identities.to_vec();
        Ok(())
    }

    /// Re-read the configured file-backed identities from disk and swap them in.
    ///
    /// In-memory identities are reused as-is. On any error the current set keeps
    /// serving and the error is returned.
    pub fn reload(&mut self) -> io::Result<()> {
        let resolver = self.tls_resolver()?;
        let mut specs = Vec::with_capacity(self.identity_specs.len());
        for id in &self.identity_specs {
            specs.push(id.reread()?);
        }
        let default = match &self.default_spec {
            Some(d) => Some(d.reread()?),
            None => None,
        };
        resolver.reload(&specs, default.as_ref())?;
        self.identity_specs = specs;
        self.default_spec = default;
        Ok(())
    }

    fn tls_resolver(&self) -> io::Result<Arc<CertResolver>> {
        self.resolver.clone().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "rt-http: cleartext server has no TLS identity",
            )
        })
    }

    /// The file paths backing this server's identities (cert, key), for auto-watch.
    pub fn identity_file_paths(&self) -> Vec<(std::path::PathBuf, std::path::PathBuf)> {
        let mut out = Vec::new();
        for id in self.identity_specs.iter().chain(self.default_spec.iter()) {
            if let Some((cert, key)) = id.file_paths() {
                out.push((cert.to_path_buf(), key.to_path_buf()));
            }
        }
        out
    }

    /// Run one tick for the completions a single reactor drain produced
    /// (`rt-core`'s `op_ring_drain` passes them in). One drain ⇒ at most one
    /// count-cell publish, so one drain still yields one batch (`CONTRACTS` §4).
    pub fn tick(
        &mut self,
        signals: &mut Signals,
        completions: &[rt_ring::Completion],
    ) -> io::Result<TickReport> {
        let mut report = TickReport::default();
        self.handshake_budget = super::HANDSHAKES_PER_TICK;
        self.drain_adopted(&mut report);

        let mut accept_fds = std::mem::take(&mut self.accept_scratch);
        let mut touched = std::mem::take(&mut self.touched_scratch);
        let mut eofs = std::mem::take(&mut self.eof_scratch);
        let mut rearms = std::mem::take(&mut self.rearm_scratch);
        let mut sends = std::mem::take(&mut self.send_scratch);
        accept_fds.clear();
        touched.clear();
        eofs.clear();
        rearms.clear();
        sends.clear();

        for c in completions {
            if Some(c.op) == self.accept_op {
                if c.result >= 0 {
                    accept_fds.push(c.result as RawFd);
                    if !c.more() {
                        // A positive completion without MORE means the multishot
                        // accept is no longer armed; re-submit it.
                        if self.accepting {
                            self.rearm_accept(&mut report);
                        } else {
                            self.accept_op = None;
                        }
                    }
                } else if !c.more() {
                    // The multishot accept terminated. A peer aborting between SYN
                    // and accept (or fd/memory pressure) is transient and must not
                    // silence the listener; re-arm and keep accepting.
                    if self.accepting && rt_ring::accept_retryable(c.result) {
                        self.rearm_accept(&mut report);
                    } else {
                        self.accept_op = None;
                        if self.accepting {
                            self.accepting = false;
                            report.errors += 1;
                            eprintln!("jsrex: http listener accept failed: {}", c.result);
                        }
                    }
                }
            } else if let Some(&cid) = self.recv_index.get(&c.op) {
                if self.closing.contains_key(&cid) {
                    self.settle_closing_recv(cid, c, &mut report);
                } else if self.conns.get(&cid).is_some_and(|conn| conn.ktls_arming) {
                    // Any completion for an arming connection is progress: feed
                    // ciphertext delivered before the cancel, and run phase two on
                    // the terminal CQE. The terminal CQE must touch the connection
                    // even without bytes: the repump scheduled by the activation
                    // tick may already be spent, and without a touch nothing
                    // installs the keys or re-arms the read.
                    if !touched.contains(&cid) {
                        touched.push(cid);
                    }
                    if !c.more() || c.result <= 0 {
                        self.armed_recv.remove(&c.op);
                        self.recv_index.remove(&c.op);
                        if let Some(conn) = self.conns.get_mut(&cid) {
                            conn.recv_armed = false;
                        }
                    }
                } else if self.conns.get(&cid).is_some_and(|conn| conn.rx_switching) {
                    // The cancel that changes the receive mode. Data it delivered
                    // before terminating still belongs to the connection.
                    if c.result > 0 && !touched.contains(&cid) {
                        touched.push(cid);
                    }
                    if !c.more() || c.result <= 0 {
                        self.armed_recv.remove(&c.op);
                        if let Some(conn) = self.conns.get_mut(&cid) {
                            if conn.rx_armed_one_shot && c.result > 0 {
                                conn.ktls_rx_len = c.result as usize;
                            }
                            conn.recv_armed = false;
                        }
                        if !touched.contains(&cid) {
                            touched.push(cid);
                        }
                        if let Some(mut conn) = self.conns.remove(&cid) {
                            self.finish_rx_switch(&mut conn);
                            self.conns.insert(cid, conn);
                        }
                    }
                } else if c.result > 0 {
                    if !touched.contains(&cid) {
                        touched.push(cid);
                    }
                    // A multishot recv that delivered data without MORE is no
                    // longer armed. Without this the connection goes deaf, never
                    // sees EOF, and leaks as CLOSE-WAIT after the peer leaves.
                    if !c.more() {
                        self.armed_recv.remove(&c.op);
                        // A one-shot kTLS receive is re-armed only after its pump
                        // consumed the buffer: a second recv would overwrite it.
                        let one_shot = self
                            .conns
                            .get_mut(&cid)
                            .map(|conn| {
                                if conn.rx_armed_one_shot {
                                    conn.ktls_rx_len = c.result as usize;
                                }
                                conn.recv_armed = false;
                                conn.rx_armed_one_shot
                            })
                            .unwrap_or(false);
                        if one_shot {
                            if !self.rx_rearm.contains(&cid) {
                                self.rx_rearm.push(cid);
                            }
                        } else if !rearms.contains(&cid) {
                            rearms.push(cid);
                        }
                    }
                } else if c.result == -ENOBUFS {
                    self.armed_recv.remove(&c.op);
                    if !rearms.contains(&cid) {
                        rearms.push(cid);
                    }
                } else {
                    self.armed_recv.remove(&c.op);
                    eofs.push(cid);
                }
            } else if let Some(&cid) = self.send_index.get(&c.op) {
                if self.closing.contains_key(&cid) {
                    self.settle_closing_send(cid, c.op, &mut report);
                } else {
                    sends.push((cid, c.op, c.result));
                }
            }
        }

        for fd in accept_fds.drain(..) {
            if self.accepting {
                if self.adopt(fd, &mut report).is_err() {
                    sys::close(fd);
                    report.errors += 1;
                }
            } else {
                sys::close(fd);
            }
        }
        for (cid, op, result) in sends.drain(..) {
            super::tx::finish_send(
                &mut self.conns,
                &self.tx,
                &self.reactor,
                &mut self.send_index,
                &mut self.flushq,
                cid,
                op,
                result,
                &mut report,
            );
        }
        for &cid in &touched {
            self.collect_recv(cid);
        }
        for cid in eofs.drain(..) {
            if let Some(conn) = self.conns.get_mut(&cid) {
                conn.read_closed = true;
            }
        }
        for cid in rearms.drain(..) {
            if self.rearm_recv(cid).is_err() {
                self.fail_conn(cid, &mut report);
            }
        }

        // Drive the TLS state machine and stage any complete requests. Only
        // connections with fresh ciphertext, or one whose previous pump stopped
        // early (full slot, queued ciphertext, paused body stream), need a visit;
        // an idle keep-alive connection costs nothing.
        for cid in self.repump.drain(..) {
            if !touched.contains(&cid) {
                touched.push(cid);
            }
        }
        for cid in touched.drain(..) {
            if self.pump(cid, &mut report).is_err() {
                self.fail_conn(cid, &mut report);
            }
        }
        self.flush_rx_rearm(&mut report);
        #[cfg(debug_assertions)]
        assert_ktls_switch_can_progress(self);

        self.flush_sse(signals, &mut report);
        self.flush_h2_output(&mut report);
        self.flush_tunnels(&mut report);
        self.flush_all_tls(&mut report);

        if self.count != self.published {
            signals.set(self.connection_cell, self.count);
            self.published = self.count;
        }

        // Close connections whose output has fully drained.
        let mut closable = std::mem::take(&mut self.close_scratch);
        closable.extend(
            self.conns
                .iter()
                .filter(|(_, c)| {
                    (c.close_after_flush || c.read_closed)
                        && c.inflight.is_none()
                        && c.tx_len == 0
                        && c.pending_out() == 0
                        && c.file_send.is_none()
                })
                .map(|(id, _)| *id),
        );
        for cid in &closable {
            self.close_conn(*cid, &mut report);
        }
        closable.clear();
        self.close_scratch = closable;
        self.sweep_retiring(&mut report);

        self.accept_scratch = accept_fds;
        self.touched_scratch = touched;
        self.eof_scratch = eofs;
        self.rearm_scratch = rearms;
        self.send_scratch = sends;
        Ok(report)
    }

    fn adopt(&mut self, fd: RawFd, report: &mut TickReport) -> io::Result<()> {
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
                rx_mode: super::RxMode::Multishot,
                rx_want: super::RxMode::Multishot,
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
    fn collect_recv(&mut self, cid: ConnId) {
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
fn assert_ktls_switch_can_progress(server: &Server) {
    for conn in server.conns.values() {
        if !conn.ktls_arming || conn.recv_armed || conn.rx_switching {
            continue;
        }
        debug_assert!(
            super::ktls::drained(conn) || server.rx_rearm.contains(&conn.id),
            "rt-http: connection {} is arming kTLS but no read is queued for the ciphertext phase two needs",
            conn.id,
        );
    }
}

