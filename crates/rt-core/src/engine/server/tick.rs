use std::os::fd::RawFd;

use rt_ring::{BufRef, Completion};
use rt_signals::Signals;

use super::NetServer;
use crate::engine::ENOBUFS;

impl NetServer {
    /// Process this tick's completions for the server, flush SSE frames, then
    /// publish the connection count.
    pub(crate) fn tick(&mut self, signals: &mut Signals, completions: &[Completion]) {
        // Release last tick's receive refs (they were valid for one tick).
        let held: Vec<BufRef> = std::mem::take(&mut self.held_recv);
        for r in held {
            self.reactor.release(r);
        }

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
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;

        for c in completions {
            if Some(c.op) == self.accept_op {
                if c.result >= 0 {
                    accept_fds.push(c.result as RawFd);
                    if !c.more() {
                        self.rearm_accept();
                    }
                } else if !c.more() {
                    // A terminated multishot accept: re-arm on transient errors so
                    // an aborted peer cannot silence the listener.
                    if rt_ring::accept_retryable(c.result) {
                        self.rearm_accept();
                    } else {
                        self.accept_op = None;
                        eprintln!("rt:net: listener accept failed: {}", c.result);
                    }
                }
            } else if let Some(&cid) = self.recv_index.get(&c.op) {
                if c.result > 0 {
                    if self.cget(cid).map_or(false, |conn| conn.touched != epoch) {
                        if let Some(conn) = self.cget_mut(cid) {
                            conn.touched = epoch;
                        }
                        touched.push(cid);
                    }
                    // A multishot recv that delivered data without MORE is no
                    // longer armed; re-arm it or the connection stops reading
                    // and leaks once the peer closes.
                    if !c.more() && !rearms.contains(&cid) {
                        rearms.push(cid);
                    }
                } else if c.result == -ENOBUFS {
                    // Transient buffer exhaustion, not EOF: the multishot recv
                    // was terminated for lack of a free provided buffer. Re-arm.
                    if !rearms.contains(&cid) {
                        rearms.push(cid);
                    }
                } else {
                    eofs.push(cid);
                }
            } else if let Some(&cid) = self.send_index.get(&c.op) {
                sends.push((cid, c.op, c.result));
            }
        }

        for fd in accept_fds.drain(..) {
            if let Some(channel) = self.pass_to.clone() {
                // Pure acceptor: hand the socket straight to a worker with its
                // request bytes still queued. On failure the connection is
                // dropped visibly (the client sees a reset) — never silently.
                if let Err(e) = rt_ring::net::handoff::send(&channel, fd) {
                    eprintln!("rt:net: handoff send failed; dropping connection: {e}");
                }
                // Our copy closes either way; the receiver holds its own via SCM_RIGHTS.
                unsafe { libc::close(fd) };
            } else {
                self.adopt(fd);
            }
        }
        for (cid, op, result) in sends.drain(..) {
            self.finish_send(cid, op, result);
        }
        for cid in touched.drain(..) {
            self.pump_reads(cid);
        }
        for cid in eofs.drain(..) {
            self.on_eof(cid);
        }
        // Re-arm after releases, so a terminated recv finds a free buffer. A
        // connection that cannot be re-armed would go deaf and leak; close it.
        for cid in rearms.drain(..) {
            if self.rearm_recv(cid).is_err() {
                self.close_conn(cid);
            }
        }

        // An adopt-only server picks up every connection handed in over its
        // channel since the last tick (non-blocking).
        if let Some(channel) = self.adopt_channel.clone() {
            loop {
                match rt_ring::net::handoff::recv(&channel) {
                    Ok(Some(fd)) => self.adopt_owned(fd),
                    // Nothing ready (or the channel is not open yet): retry next tick.
                    Ok(None) | Err(_) => break,
                }
            }
            self.drain_ws_handoffs(&channel);
        }

        // SSE rides the same tick: read each subscribed source cell and emit a
        // frame when its value moved (never once per subscription, §4).
        self.flush_sse(signals);

        if self.count != self.published {
            signals.set(self.connection_cell, self.count);
            self.published = self.count;
        }

        let dirty: Vec<u64> = std::mem::take(&mut self.dirty);
        for cid in dirty {
            self.flush_conn(cid);
        }

        self.accept_scratch = accept_fds;
        self.touched_scratch = touched;
        self.eof_scratch = eofs;
        self.rearm_scratch = rearms;
        self.send_scratch = sends;
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpStream;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use rt_ring::{Completion, Op, Reactor};
    use rt_signals::Signals;

    use crate::engine::server::NetBind;

    use super::*;

    fn run<F: std::future::Future>(f: F) -> F::Output {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .expect("build tokio runtime");
        rt.block_on(f)
    }

    /// Retire the real accept op so a synthetic terminal completion cannot
    /// leave a second multishot accept armed on the same listener.
    async fn retire_accept(
        server: &mut NetServer,
        reactor: &Arc<Reactor>,
        signals: &mut Signals,
    ) -> rt_ring::OpId {
        let real = server.accept_op.take().expect("accept op");
        reactor.submit(Op::Cancel { target: real }).expect("cancel");
        let mut sink = Vec::new();
        for _ in 0..10 {
            sink.clear();
            reactor.drain(&mut sink);
            server.tick(signals, &sink);
            if sink.is_empty() {
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
            }
        }
        real
    }

    #[test]
    fn transient_accept_error_rearms_the_listener() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            let mut signals = Signals::new();
            let bind = NetBind::Tcp("127.0.0.1:0".parse().expect("addr"));
            let mut server =
                NetServer::new(Arc::clone(&reactor), bind, false, &mut signals).expect("server");
            let port = server.port;
            let real = retire_accept(&mut server, &reactor, &mut signals).await;

            server.accept_op = Some(real);
            let aborted = Completion {
                op: real,
                result: -libc::ECONNABORTED,
                flags: 0,
            };
            server.tick(&mut signals, &[aborted]);
            let rearmed = server.accept_op.expect("re-armed accept op");
            assert_ne!(rearmed, real, "the accept op must be re-submitted");

            let _client = TcpStream::connect(("127.0.0.1", port)).expect("connect");
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut sink = Vec::new();
            while server.count == 0 && Instant::now() < deadline {
                sink.clear();
                reactor.drain(&mut sink);
                server.tick(&mut signals, &sink);
                if server.count == 0 {
                    reactor.wait(Duration::from_millis(2)).await.expect("wait");
                }
            }
            assert_eq!(
                server.count, 1,
                "the listener accepted after a transient accept error"
            );
        });
    }
}
