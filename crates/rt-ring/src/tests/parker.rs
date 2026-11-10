use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::support::run;
use crate::{FdRef, Op, Reactor};

#[test]
fn a_completion_wakes_an_idle_wait() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        let _arena = r.register_arena(4096, 4).expect("arena");
        let (sock, mut peer) = UnixStream::pair().expect("pair");
        let recv = r
            .submit(Op::Recv {
                fd: FdRef::raw(sock.as_raw_fd()),
            })
            .expect("recv");
        r.watch_op(recv);
        r.drain(&mut Vec::new());

        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let _ = peer.write_all(b"x");
        });

        let start = Instant::now();
        r.wait(Duration::from_secs(2)).await.expect("wait");
        assert!(
            start.elapsed() < Duration::from_millis(250),
            "the park slept through a completion for {:?}",
            start.elapsed()
        );
        r.unwatch_op(recv);
    });
}

#[test]
fn a_quiet_wait_returns_at_the_deadline() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        let start = Instant::now();
        r.wait(Duration::from_millis(60)).await.expect("wait");
        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(45),
            "returned before the deadline: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_secs(1),
            "overran the deadline: {elapsed:?}"
        );
    });
}

#[test]
fn a_cross_thread_wake_interrupts_a_parked_wait() {
    run(async {
        let r = Arc::new(Reactor::new(64).expect("reactor"));
        let waker = Arc::clone(&r);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            waker.wake();
        });

        let start = Instant::now();
        r.wait(Duration::from_secs(2)).await.expect("wait");
        assert!(
            start.elapsed() < Duration::from_millis(250),
            "the park ignored a cross-thread wake for {:?}",
            start.elapsed()
        );
    });
}

#[test]
fn a_ready_batch_drains_in_one_call() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        let ids: Vec<_> = (0..3).map(|_| r.submit(Op::Nop).expect("nop")).collect();
        std::thread::sleep(Duration::from_millis(20));

        let mut out = Vec::new();
        let n = r.drain(&mut out);
        assert_eq!(n, ids.len(), "a ready batch was split across drains");
        assert!(ids.iter().all(|id| out.iter().any(|c| c.op == *id)));
    });
}

#[test]
fn wait_watched_retains_its_completion() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        let nop = r.submit(Op::Nop).expect("nop");
        r.watch_op(nop);
        r.wait_watched(&[nop], Duration::from_secs(2))
            .await
            .expect("wait_watched");
        assert!(
            r.take_completion(nop).is_some(),
            "the watched completion was not retained"
        );
        r.unwatch_op(nop);
    });
}
