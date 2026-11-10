use std::time::{Duration, Instant};

use rt_ring::{Completion, Op, OpId, Reactor};

use rt_http_common::sys;

use super::handoff::{pass, HandoffConn};
use super::{Conn, ConnId, Server, TickReport};

/// How long a closing connection may keep an unsettled op before it is
/// force-retired. A kernel cancel normally settles within one drain.
pub(crate) const CLOSE_DEADLINE: Duration = Duration::from_secs(5);

/// Bound on connections allowed to linger after close. Past this the earliest
/// deadline is force-retired, so a stuck op can never hide a connection forever.
pub(crate) const GRAVEYARD_MAX: usize = 256;

pub(crate) struct DyingConn {
    pub(crate) conn: Conn,
    pub(crate) recv_done: bool,
    pub(crate) send_done: bool,
    pub(crate) deadline: Instant,
}

impl Server {
    pub(crate) fn begin_retire(&mut self, mut conn: Conn, report: &mut TickReport) {
        let recv_done = !self.armed_recv.remove(&conn.recv_op);
        release_cipher(&self.reactor, &mut conn);
        self.reactor.unwatch_op(conn.recv_op);
        let mut send_done = true;
        if let Some(inf) = &conn.inflight {
            send_done = false;
            let _ = self.reactor.submit(Op::Cancel { target: inf.op });
        }
        if !recv_done {
            let _ = self.reactor.submit(Op::Cancel {
                target: conn.recv_op,
            });
        }
        let cid = conn.id;
        let deadline = Instant::now() + CLOSE_DEADLINE;
        self.closing.insert(
            cid,
            DyingConn {
                conn,
                recv_done,
                send_done,
                deadline,
            },
        );
        self.evict_graveyard(report);
        if recv_done && send_done {
            self.retire_closing(cid, false, report);
        }
    }

    pub(crate) fn settle_closing_recv(
        &mut self,
        cid: ConnId,
        c: &Completion,
        report: &mut TickReport,
    ) {
        self.reactor.unwatch_op(c.op);
        let done = {
            let Some(dying) = self.closing.get_mut(&cid) else {
                return;
            };
            if !c.more() {
                self.armed_recv.remove(&c.op);
                dying.recv_done = true;
            }
            dying.recv_done && dying.send_done
        };
        if done {
            self.retire_closing(cid, false, report);
        }
    }

    pub(crate) fn settle_closing_send(&mut self, cid: ConnId, op: OpId, report: &mut TickReport) {
        self.send_index.remove(&op);
        let done = {
            let Some(dying) = self.closing.get_mut(&cid) else {
                return;
            };
            if dying.conn.inflight.as_ref().is_some_and(|inf| inf.op == op) {
                dying.conn.inflight = None;
                dying.send_done = true;
            }
            dying.recv_done && dying.send_done
        };
        if done {
            self.retire_closing(cid, false, report);
        }
    }

    pub(crate) fn sweep_retiring(&mut self, report: &mut TickReport) {
        let now = Instant::now();
        let forced: Vec<ConnId> = self
            .closing
            .iter()
            .filter(|(_, dying)| dying.deadline <= now)
            .map(|(cid, _)| *cid)
            .collect();
        for cid in forced {
            self.retire_closing(cid, true, report);
        }
        self.evict_graveyard(report);
    }

    pub(crate) fn finish_handoff(
        &mut self,
        mut conn: Conn,
        channel: &str,
        report: &mut TickReport,
    ) {
        release_cipher(&self.reactor, &mut conn);
        self.recv_index.remove(&conn.recv_op);
        self.release_ktls_rx(&mut conn);
        self.plain.free(conn.rx_slot);
        self.tx.free(conn.tx_slot);
        self.count = self.count.saturating_sub(1);
        if pass(channel, HandoffConn::from_conn(conn)).is_err() {
            report.errors += 1;
        }
    }

    fn retire_closing(&mut self, cid: ConnId, forced: bool, report: &mut TickReport) {
        let Some(mut dying) = self.closing.remove(&cid) else {
            return;
        };
        self.recv_index.remove(&dying.conn.recv_op);
        if let Some(inf) = dying.conn.inflight.take() {
            self.send_index.remove(&inf.op);
        }
        release_cipher(&self.reactor, &mut dying.conn);
        self.reactor.unwatch_op(dying.conn.recv_op);
        self.release_ktls_rx(&mut dying.conn);
        self.plain.free(dying.conn.rx_slot);
        self.tx.free(dying.conn.tx_slot);
        sys::close(dying.conn.fd);
        self.count = self.count.saturating_sub(1);
        report.closed += 1;
        if forced {
            self.force_retired += 1;
            report.errors += 1;
        }
    }

    fn evict_graveyard(&mut self, report: &mut TickReport) {
        while self.closing.len() > GRAVEYARD_MAX {
            let Some(cid) = self
                .closing
                .iter()
                .min_by_key(|(_, dying)| dying.deadline)
                .map(|(cid, _)| *cid)
            else {
                break;
            };
            self.retire_closing(cid, true, report);
        }
    }
}

fn release_cipher(reactor: &Reactor, conn: &mut Conn) {
    for r in conn.cipher.drain(..) {
        reactor.release(r);
    }
}
