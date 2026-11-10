use std::io;
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{FdRef, Op, OpId};

use rt_net_common::sys;

use super::{ConnId, ConnState, Connection, Handler, Server, TickReport};

/// How long an HTTP connection may sit silent before it is retired. Only
/// keep-alive connections are reaped; SSE and WebSocket are exempt.
pub(super) const KEEPALIVE_TIMEOUT: Duration = Duration::from_secs(75);

impl<H: Handler> Server<H> {
    /// The bound TCP address, when listening on TCP.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local
    }

    /// The bound Unix socket path, when listening on one.
    pub fn unix_path(&self) -> Option<&std::path::Path> {
        self.unix_path.as_deref()
    }

    /// The native cell reporting the live connection count.
    pub fn connection_count_cell(&self) -> rt_signals::CellId {
        self.connection_cell
    }

    /// The current live connection count.
    pub fn connection_count(&self) -> u32 {
        self.count_value
    }

    /// How many connections were force-retired because an owned op never
    /// produced a terminal CQE before the close deadline.
    pub fn force_retired(&self) -> u64 {
        self.force_retired
    }

    /// A snapshot of the current connections.
    pub fn connections(&self) -> Vec<Connection> {
        self.conns
            .values()
            .map(|c| Connection {
                id: c.id,
                peer: c.peer,
                requests: c.requests,
                open: !c.read_closed,
            })
            .collect()
    }

    /// Run one tick: one [`Reactor::drain`], then accept/recv/send processing,
    /// SSE framing, the connection-count publish, and the tick's single drained
    /// batch in [`TickReport::batch`].
    pub fn tick(&mut self, signals: &mut rt_signals::Signals) -> io::Result<TickReport> {
        let mut report = TickReport::default();

        self.completions.clear();
        report.completions = self.reactor.drain(&mut self.completions);

        let mut accept_fds: Vec<RawFd> = Vec::new();
        let mut touched: Vec<ConnId> = Vec::new();
        let mut eofs: Vec<ConnId> = Vec::new();
        let mut rearms: Vec<ConnId> = Vec::new();
        let mut sends: Vec<(ConnId, OpId, i32)> = Vec::new();

        for idx in 0..self.completions.len() {
            let c = self.completions[idx];
            if c.op == self.accept_op {
                if c.result >= 0 {
                    accept_fds.push(c.result as RawFd);
                }
            } else if let Some(cid) = self.recv_index.get(&c.op).copied() {
                if self.closing.contains_key(&cid) {
                    self.settle_closing_recv(cid, &c, &mut report);
                } else if c.result > 0 {
                    if !touched.contains(&cid) {
                        touched.push(cid);
                    }
                    if !c.more() {
                        self.armed_recv.remove(&c.op);
                        if !rearms.contains(&cid) {
                            rearms.push(cid);
                        }
                    }
                } else if c.result == -libc::ENOBUFS {
                    // Transient: the provided-buffer ring had no free buffer, so
                    // the kernel terminated the multishot `Recv`. Re-arm it — do
                    // not mistake buffer exhaustion for EOF.
                    self.armed_recv.remove(&c.op);
                    if !rearms.contains(&cid) {
                        rearms.push(cid);
                    }
                } else {
                    self.armed_recv.remove(&c.op);
                    eofs.push(cid);
                }
            } else if let Some(cid) = self.send_index.get(&c.op).copied() {
                if self.closing.contains_key(&cid) {
                    self.settle_closing_send(cid, c.op, &mut report);
                } else {
                    sends.push((cid, c.op, c.result));
                }
            }
        }

        for fd in accept_fds {
            self.adopt(fd, &mut report)?;
        }
        for (cid, op, result) in sends {
            self.finish_send(cid, op, result, &mut report)?;
        }
        // Process recv data (which releases buffers) before re-arming, so a
        // re-armed `Recv` has the best chance of finding a free buffer.
        for cid in touched {
            self.drive_recv(cid, &mut report)?;
        }
        for cid in eofs {
            self.on_eof(cid, &mut report);
        }
        for cid in rearms {
            self.rearm_recv(cid)?;
        }

        self.flush_sse(signals, &mut report)?;

        if self.count_value != self.published_count {
            signals.set(self.connection_cell, self.count_value);
            self.published_count = self.count_value;
        }

        let ids: Vec<ConnId> = self.conns.keys().copied().collect();
        for cid in ids {
            self.flush_conn(cid)?;
        }

        // Close connections whose output has fully drained.
        let closable: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, c)| c.close_after_flush && c.tx_idle())
            .map(|(id, _)| *id)
            .collect();
        for cid in closable {
            self.close_conn(cid, &mut report);
        }
        self.sweep_idle(&mut report);
        self.sweep_retiring(&mut report);

        report.batch = signals.drain();
        Ok(report)
    }

    fn adopt(&mut self, fd: RawFd, report: &mut TickReport) -> io::Result<()> {
        let peer = sys::peer_addr(fd).ok();
        let recv_op = match self.reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
            Ok(op) => op,
            Err(e) => {
                sys::close(fd);
                return Err(e);
            }
        };

        let id = self.next_id;
        self.next_id += 1;
        self.recv_index.insert(recv_op, id);
        self.armed_recv.insert(recv_op);
        self.conns.insert(
            id,
            ConnState {
                id,
                fd,
                peer,
                recv_op,
                inbuf: Vec::new(),
                accum: None,
                inflight: None,
                ws_out: Vec::new(),
                ws_out_pos: 0,
                read_closed: false,
                close_after_flush: false,
                requests: 0,
                last_active: Instant::now(),
                sse: None,
                ws: None,
            },
        );
        self.count_value += 1;
        report.accepted += 1;
        Ok(())
    }

    fn drive_recv(&mut self, cid: ConnId, report: &mut TickReport) -> io::Result<()> {
        // A clone keeps the arena borrow off `self`, so `self.consume` may take
        // `&mut self`.
        let reactor = Arc::clone(&self.reactor);
        let recv_op = match self.conns.get_mut(&cid) {
            Some(c) => {
                c.last_active = Instant::now();
                c.recv_op
            }
            None => return Ok(()),
        };
        let refs = reactor.take_refs(recv_op);
        let mut index = 0;
        while index < refs.len() {
            let r = refs[index];
            let snapshot = self.conns.get(&cid).map(|c| {
                (
                    c.fd,
                    c.accum.as_ref().map(|acc| acc.slot),
                    c.inflight.as_ref().map(|inf| (inf.op, inf.slot)),
                )
            });
            let closed = {
                let arena = reactor.arena(r.arena);
                let bytes = &arena[r.offset as usize..(r.offset as usize + r.len as usize)];
                match self.consume(cid, bytes, report) {
                    Ok(closed) => closed,
                    Err(_) => {
                        for rest in &refs[index..] {
                            reactor.release(*rest);
                        }
                        if let Some((fd, accum, inflight)) = snapshot {
                            self.lose_conn(recv_op, fd, accum, inflight, report);
                        }
                        return Ok(());
                    }
                }
            };
            reactor.release(r);
            index += 1;
            if closed {
                break;
            }
        }
        for rest in &refs[index..] {
            reactor.release(*rest);
        }
        Ok(())
    }

    fn lose_conn(
        &mut self,
        recv_op: OpId,
        fd: RawFd,
        accum: Option<u32>,
        inflight: Option<(OpId, u32)>,
        report: &mut TickReport,
    ) {
        self.recv_index.remove(&recv_op);
        self.armed_recv.remove(&recv_op);
        let _ = self.reactor.submit(Op::Cancel { target: recv_op });
        if let Some(slot) = accum {
            self.tx.free(slot);
        }
        if let Some((op, slot)) = inflight {
            self.send_index.remove(&op);
            self.tx.free(slot);
        }
        sys::close(fd);
        self.count_value = self.count_value.saturating_sub(1);
        report.errors += 1;
    }

    /// Retire keep-alive connections that have seen no traffic for
    /// [`KEEPALIVE_TIMEOUT`]. Without this a peer that vanishes without a FIN
    /// pins its fd, receive slot, and transmit slot forever.
    fn sweep_idle(&mut self, report: &mut TickReport) {
        let now = Instant::now();
        let idle: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, conn)| conn.idle_past(now))
            .map(|(cid, _)| *cid)
            .collect();
        for cid in idle {
            self.close_conn(cid, report);
        }
    }

    /// Re-submit the multishot `Recv` for a connection whose op was terminated
    /// for lack of a provided buffer (`-ENOBUFS`). The data stays in the socket,
    /// so this loses nothing.
    fn rearm_recv(&mut self, cid: ConnId) -> io::Result<()> {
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
        }
        Ok(())
    }
}
