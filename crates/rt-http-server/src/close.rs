use rt_ring::Op;

use rt_http_common::sys;

use super::tx::tls_failed;
use super::{Conn, ConnId, Server, TickReport};

impl Server {
    /// Retire a connection as one unit: cancel its ops, release every uncollected
    /// payload ref, and free its slots and fd only once each op's terminal CQE
    /// has been reaped (or the graveyard deadline expires).
    pub(crate) fn close_conn(&mut self, cid: ConnId, report: &mut TickReport) {
        self.drop_conn_requests(cid);
        self.forget_pending(cid);
        let Some(conn) = self.conns.remove(&cid) else {
            return;
        };
        self.begin_retire(conn, report);
    }

    /// Graceful drain: stop accepting and send every HTTP/2 peer a `NO_ERROR`
    /// GOAWAY naming the highest stream processed, so it can retry idempotent
    /// requests. Connections close once their output drains.
    pub fn shutdown(&mut self) {
        self.begin_shutdown();
    }

    pub(crate) fn begin_shutdown(&mut self) {
        if !self.accepting {
            return;
        }
        self.accepting = false;
        if let Some(accept_op) = self.accept_op {
            let _ = self.reactor.submit(Op::Cancel { target: accept_op });
        }
        for conn in self.conns.values_mut() {
            if let Some(state) = conn.h2.as_mut() {
                state.conn.goaway(rt_http_common::http2::NO_ERROR);
            }
            conn.close_after_flush = true;
        }
    }

    /// Final best-effort flush for [`Drop`]: GOAWAY was queued by
    /// [`begin_shutdown`](Self::begin_shutdown), and the ring is about to be torn
    /// down, so write the frames straight to the socket.
    pub(crate) fn flush_shutdown(&mut self) {
        for conn in self.conns.values_mut() {
            if conn.inflight.is_some() || conn.tx_len > 0 {
                continue;
            }
            let mut plain = conn
                .h2
                .as_mut()
                .map(|s| s.conn.take_out())
                .unwrap_or_default();
            plain.extend_from_slice(&conn.out[conn.out_off..]);
            let wire = encrypt_direct(conn, &plain);
            if !wire.is_empty() {
                let _ = sys::send_all(conn.fd, &wire);
            }
        }
    }
}

fn encrypt_direct(conn: &mut Conn, plain: &[u8]) -> Vec<u8> {
    if tls_failed(conn) || plain.is_empty() {
        return Vec::new();
    }
    if conn.tls.is_none() {
        return plain.to_vec();
    }
    let Some(tls) = conn.tls.as_mut() else {
        return Vec::new();
    };
    let mut off = 0;
    while off < plain.len() {
        match tls.write(&plain[off..]) {
            Ok(0) => break,
            Ok(n) => off += n,
            Err(_) => return Vec::new(),
        }
    }
    let mut wire = Vec::new();
    while tls.wants_write() {
        match tls.write_tls(&mut wire) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    wire
}
