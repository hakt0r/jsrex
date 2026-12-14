use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;

use rt_ring::{FdRef, Op};

use super::*;
use rt_http_common::arena::{self, SlotArena};

fn run<F: std::future::Future>(f: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime");
    rt.block_on(f)
}

fn session_on(reactor: &Arc<Reactor>) -> (H2Session, i32) {
    arena::ensure_recv_arena(reactor).expect("recv arena");
    let (sock, peer) = UnixStream::pair().expect("socketpair");
    sock.set_nonblocking(true).expect("nonblocking");
    let fd = sock.as_raw_fd();
    let recv_op = reactor
        .submit(Op::Recv { fd: FdRef::raw(fd) })
        .expect("recv");
    let tx = SlotArena::new(
        Arc::clone(reactor),
        arena::TX_SLOT,
        super::super::CLIENT_TX_COUNT,
    )
    .expect("tx arena");
    let link = Link::clear(reactor, fd, recv_op, tx);
    std::mem::forget(sock);
    std::mem::forget(peer);
    (
        H2Session::new(SessionKey::new("http", "test", 80, "h2"), reactor, link),
        fd,
    )
}

async fn settle(reactor: &Reactor) {
    for _ in 0..100 {
        let _ = reactor.wait(Duration::from_millis(10)).await;
        route_fresh(reactor);
        if reactor.watched_ops() == 0 {
            return;
        }
    }
}

#[test]
fn close_unwatches_a_pending_send() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let (mut session, _fd) = session_on(&reactor);
        let pending = reactor
            .submit(Op::Timeout {
                duration: Duration::from_secs(30),
            })
            .expect("timeout");
        reactor.watch_op(pending);
        session.inflight = Some(Inflight {
            op: pending,
            total: 1,
            sent: 0,
            deadline: Instant::now() + Duration::from_secs(30),
        });
        assert_eq!(reactor.watched_ops(), 2, "recv + send are watched");
        session.close();
        settle(&reactor).await;
        assert_eq!(reactor.watched_ops(), 0, "close must settle every op");
    });
}

#[test]
fn close_prunes_a_completed_but_unconsumed_send() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let (mut session, _fd) = session_on(&reactor);
        let done = reactor.submit(Op::Nop).expect("nop");
        reactor.watch_op(done);
        reactor.drain(&mut Vec::new());
        assert_eq!(reactor.retained_completions(), 1, "send completed");
        session.inflight = Some(Inflight {
            op: done,
            total: 1,
            sent: 0,
            deadline: Instant::now() + Duration::from_secs(30),
        });
        session.close();
        settle(&reactor).await;
        assert_eq!(reactor.watched_ops(), 0, "close must settle every op");
        assert_eq!(
            reactor.retained_completions(),
            0,
            "close must drop parked completions"
        );
    });
}

#[test]
fn a_parked_session_observes_fin_before_reuse() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        arena::ensure_recv_arena(&reactor).expect("recv arena");
        let (sock, peer) = UnixStream::pair().expect("socketpair");
        sock.set_nonblocking(true).expect("nonblocking");
        let fd = sock.as_raw_fd();
        let recv_op = reactor
            .submit(Op::Recv { fd: FdRef::raw(fd) })
            .expect("recv");
        let tx = SlotArena::new(
            Arc::clone(&reactor),
            arena::TX_SLOT,
            super::super::CLIENT_TX_COUNT,
        )
        .expect("tx arena");
        let link = Link::clear(&reactor, fd, recv_op, tx);
        let mut session =
            H2Session::new(SessionKey::new("http", "test", 80, "h2"), &reactor, link);
        session.pause();
        peer.shutdown(std::net::Shutdown::Write).expect("fin");
        for _ in 0..100 {
            let _ = reactor.wait(Duration::from_millis(10)).await;
            reactor.drain(&mut Vec::new());
            if reactor.retained_completions() > 0 {
                break;
            }
        }
        session.resume().expect("resume");
        let _ = session.pump();
        assert!(session.link.eof(), "a parked session must see the peer FIN");
        assert!(!session.reusable(), "a closed peer is not reusable");
        session.close();
        settle(&reactor).await;
        std::mem::forget(sock);
        std::mem::forget(peer);
    });
}

#[test]
fn a_parked_session_does_not_pin_its_reactor() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let weak = Arc::downgrade(&reactor);
        let key = SessionKey::new("http", "test", 80, "h2");
        let (session, _fd) = session_on(&reactor);
        put(session);

        for _ in 0..100 {
            if weak.strong_count() == 1 {
                break;
            }
            let _ = reactor.wait(Duration::from_millis(5)).await;
            reactor.drain(&mut Vec::new());
            sweep_idle(&reactor);
        }
        assert_eq!(
            weak.strong_count(),
            1,
            "the idle sweep must release the tx arena"
        );

        drop(reactor);

        assert_eq!(
            weak.strong_count(),
            0,
            "a parked session must not pin the reactor"
        );

        let mut guard = lock();
        if let Some(mut sessions) = guard.remove(&(weak.as_ptr() as usize, key)) {
            sessions.clear();
        }
    });
}

#[test]
fn a_stalled_send_times_out() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let (mut session, _fd) = session_on(&reactor);
        let stalled = reactor
            .submit(Op::Timeout {
                duration: Duration::from_secs(30),
            })
            .expect("timeout");
        reactor.watch_op(stalled);
        session.inflight = Some(Inflight {
            op: stalled,
            total: 1,
            sent: 0,
            deadline: Instant::now() - Duration::from_millis(1),
        });
        let e = session.pump().expect_err("a stalled send must fail");
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        session.close();
        settle(&reactor).await;
        assert_eq!(reactor.watched_ops(), 0, "close settles the stalled send");
    });
}
