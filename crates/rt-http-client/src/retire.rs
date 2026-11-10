use std::io;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use rt_ring::{FdRef, Op, OpId, Reactor};

use rt_http_common::sys;

/// A cancel CQE normally settles within one tick; past this the ring is assumed
/// wedged and the fd is closed anyway so a peer cannot pin it forever.
const RETIRE_DEADLINE: Duration = Duration::from_secs(2);

struct Retiring {
    reactor: Weak<Reactor>,
    fd: i32,
    pending: Vec<OpId>,
    deadline: Instant,
}

impl Retiring {
    fn settle(self, reactor: &Reactor) {
        for op in self.pending {
            reactor.unwatch_op(op);
        }
        sys::close(self.fd);
    }
}

/// Everything a client connection must retire as one unit before its fd may go.
///
/// The reactor is held weakly: a parked session must not pin the runtime it was
/// created on. The live runtime owns the strong reference; operations upgrade
/// per use and fail once that owner is gone.
pub(crate) struct ConnectionOwner {
    reactor: Weak<Reactor>,
    pub(crate) fd: i32,
    pub(crate) recv_op: OpId,
    pub(crate) send_op: Option<OpId>,
}

impl ConnectionOwner {
    pub(crate) fn new(reactor: &Arc<Reactor>, fd: i32, recv_op: OpId) -> Self {
        // Watch the recv op at arm time: a completion that lands before the
        // owner first drains would be routed away by another op's waiter and
        // only recoverable through a tick this connection may never get.
        reactor.watch_op(recv_op);
        Self {
            reactor: Arc::downgrade(reactor),
            fd,
            recv_op,
            send_op: None,
        }
    }

    pub(crate) fn reactor(&self) -> io::Result<Arc<Reactor>> {
        self.reactor.upgrade().ok_or_else(reactor_gone)
    }

    pub(crate) fn watch_recv(&self) {
        if let Some(reactor) = self.reactor.upgrade() {
            reactor.watch_op(self.recv_op);
        }
    }

    /// Replace a terminated multishot receive. A watched op that completed with
    /// `MORE` clear is gone from the slab but stays in `interest`; once the slab
    /// reuses its id, that completion is parked in `retained` and its payload ref
    /// is never taken. Unwatch before the id can be handed out again.
    pub(crate) fn rearm_recv(&mut self, reactor: &Arc<Reactor>) -> io::Result<()> {
        reactor.unwatch_op(self.recv_op);
        self.recv_op = reactor.submit(Op::Recv {
            fd: FdRef::raw(self.fd),
        })?;
        reactor.watch_op(self.recv_op);
        Ok(())
    }

    pub(crate) fn set_send(&mut self, op: Option<OpId>) {
        self.send_op = op;
    }

    pub(crate) fn close(&mut self) {
        self.close_with(None);
    }

    pub(crate) fn close_with(&mut self, extra: Option<OpId>) {
        let fd = std::mem::replace(&mut self.fd, -1);
        if fd < 0 {
            return;
        }
        let mut ops = vec![self.recv_op];
        ops.extend(self.send_op.take());
        ops.extend(extra);
        match self.reactor.upgrade() {
            Some(reactor) => retire(&reactor, fd, ops),
            None => sys::close(fd),
        }
    }
}

impl Drop for ConnectionOwner {
    /// A dropped owner must not leave its recv op watched: no later completion
    /// would be routed to anything, so it would sit in `retained` forever.
    /// `close` is idempotent, so an explicit earlier close is a no-op here.
    fn drop(&mut self) {
        self.close();
    }
}

/// Close every fd whose cancel CQEs have landed. Called once per drive pass.
pub(crate) fn progress(reactor: &Reactor) {
    let mut guard = graveyard().lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_empty() {
        return;
    }
    let mut keep = Vec::with_capacity(guard.len());
    for mut entry in guard.drain(..) {
        match entry.reactor.upgrade() {
            Some(live) if Arc::as_ptr(&live) == reactor as *const Reactor => {
                let mut remaining = Vec::new();
                for op in entry.pending.drain(..) {
                    if live.take_completion(op).is_some() {
                        live.unwatch_op(op);
                    } else {
                        remaining.push(op);
                    }
                }
                entry.pending = remaining;
                if entry.pending.is_empty() || Instant::now() >= entry.deadline {
                    entry.settle(&live);
                } else {
                    keep.push(entry);
                }
            }
            Some(_) => keep.push(entry),
            None => sys::close(entry.fd),
        }
    }
    guard.extend(keep);
}

fn reactor_gone() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "rt-http: reactor is gone")
}

fn retire(reactor: &Arc<Reactor>, fd: i32, mut ops: Vec<OpId>) {
    ops.sort_unstable();
    ops.dedup();
    let mut pending = Vec::with_capacity(ops.len());
    for op in ops {
        pending.extend(cancel(reactor, op));
        drain_refs(reactor, op);
        reactor.unwatch_op(op);
    }
    if pending.is_empty() {
        sys::close(fd);
        return;
    }
    graveyard()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(Retiring {
            reactor: Arc::downgrade(reactor),
            fd,
            pending,
            deadline: Instant::now() + RETIRE_DEADLINE,
        });
    progress(reactor);
}

fn cancel(reactor: &Reactor, target: OpId) -> Option<OpId> {
    let op = reactor.submit(Op::Cancel { target }).ok()?;
    reactor.watch_op(op);
    Some(op)
}

fn drain_refs(reactor: &Reactor, op: OpId) {
    for r in reactor.take_refs(op) {
        reactor.release(r);
    }
}

fn graveyard() -> &'static Mutex<Vec<Retiring>> {
    static GRAVEYARD: OnceLock<Mutex<Vec<Retiring>>> = OnceLock::new();
    GRAVEYARD.get_or_init(|| Mutex::new(Vec::new()))
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::UnixStream;

    use rt_ring::FdRef;

    use super::*;
    use rt_http_common::arena;

    fn run<F: std::future::Future>(f: F) -> F::Output {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .expect("build tokio runtime");
        rt.block_on(f)
    }

    async fn settle(reactor: &Reactor) {
        for _ in 0..100 {
            let _ = reactor.wait(Duration::from_millis(10)).await;
            reactor.drain(&mut Vec::new());
            progress(reactor);
            if reactor.watched_ops() == 0 {
                return;
            }
        }
    }

    #[test]
    fn close_releases_uncollected_recv_refs() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            arena::ensure_recv_arena(&reactor).expect("recv arena");
            let (sock, mut peer) = UnixStream::pair().expect("pair");
            sock.set_nonblocking(true).expect("nonblocking");
            let fd = sock.as_raw_fd();
            let recv_op = reactor
                .submit(Op::Recv { fd: FdRef::raw(fd) })
                .expect("recv");
            peer.write_all(b"orphan").expect("write");
            for _ in 0..100 {
                let _ = reactor.wait(Duration::from_millis(10)).await;
                reactor.drain(&mut Vec::new());
                if reactor.ready_refs() > 0 {
                    break;
                }
            }
            assert_eq!(reactor.ready_refs(), 1, "recv delivered a payload ref");

            let mut owner = ConnectionOwner::new(&reactor, fd, recv_op);
            owner.close();
            assert_eq!(reactor.ready_refs(), 0, "close kept the recv slot");

            settle(&reactor).await;
            std::mem::forget(sock);
            std::mem::forget(peer);
        });
    }

    #[test]
    fn rearming_a_terminated_recv_does_not_stack_watches() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            arena::ensure_recv_arena(&reactor).expect("recv arena");
            let (sock, peer) = UnixStream::pair().expect("pair");
            sock.set_nonblocking(true).expect("nonblocking");
            let fd = sock.as_raw_fd();
            let recv_op = reactor
                .submit(Op::Recv { fd: FdRef::raw(fd) })
                .expect("recv");
            let mut owner = ConnectionOwner::new(&reactor, fd, recv_op);

            for _ in 0..5 {
                let old = owner.recv_op;
                let cancel = reactor
                    .submit(Op::Cancel { target: old })
                    .expect("cancel");
                reactor.watch_op(cancel);
                for _ in 0..100 {
                    let _ = reactor.wait(Duration::from_millis(10)).await;
                    reactor.drain(&mut Vec::new());
                    if reactor.take_completion(cancel).is_some() {
                        break;
                    }
                }
                reactor.unwatch_op(cancel);
                assert!(
                    reactor.take_completion(old).is_some(),
                    "the multishot receive terminated"
                );

                owner.rearm_recv(&reactor).expect("rearm");
                assert_eq!(
                    reactor.watched_ops(),
                    1,
                    "a terminated receive must not stay watched across a re-arm"
                );
            }
            std::mem::forget(sock);
            std::mem::forget(peer);
        });
    }

    #[test]
    fn a_tx_slot_is_not_pooled_while_a_send_is_unsettled() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            arena::ensure_recv_arena(&reactor).expect("recv arena");
            let (sock, peer) = UnixStream::pair().expect("pair");
            sock.set_nonblocking(true).expect("nonblocking");
            let fd = sock.as_raw_fd();
            let tx = rt_http_common::arena::SlotArena::new(
                Arc::clone(&reactor),
                arena::TX_SLOT,
                crate::CLIENT_TX_COUNT,
            )
            .expect("tx arena");
            let id = tx.id();
            tx.write_at(0, 0, b"unsettled");
            let buf = tx.buf_ref(0, 0, 9);
            reactor
                .submit(Op::Send {
                    fd: FdRef::raw(fd),
                    buf,
                })
                .expect("send");
            drop(tx);
            reactor.reclaim();

            let fresh = rt_http_common::arena::SlotArena::new(
                Arc::clone(&reactor),
                arena::TX_SLOT,
                crate::CLIENT_TX_COUNT,
            )
            .expect("fresh arena");
            assert_ne!(fresh.id(), id, "a busy tx arena was pooled under its send");

            for _ in 0..100 {
                let _ = reactor.wait(Duration::from_millis(10)).await;
                reactor.drain(&mut Vec::new());
                reactor.reclaim();
                if reactor.in_flight() == 0 {
                    break;
                }
            }
            drop(peer);
        });
    }
}
