use std::time::{Duration, Instant};

use super::support::{run, wait_all, wait_one};
use crate::{kernel_supported, ops, Op, Reactor, MIN_KERNEL_MAJOR};

#[test]
fn op_names_are_namespaced_and_unique() {
    for op in ops::ALL {
        assert!(op.starts_with("op_ring_"), "bad prefix: {op}");
    }
    let mut seen = ops::ALL.to_vec();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");
}

#[test]
fn kernel_baseline() {
    assert!(kernel_supported(MIN_KERNEL_MAJOR));
    assert!(kernel_supported(7));
    assert!(!kernel_supported(5));
    assert!(!kernel_supported(MIN_KERNEL_MAJOR - 1));
}

#[test]
fn reactor_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Reactor>();
}

#[test]
fn drain_is_non_blocking_when_empty() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let mut out = Vec::new();
        let start = Instant::now();
        assert_eq!(r.drain(&mut out), 0);
        assert!(start.elapsed() < Duration::from_millis(50));
        r.wait(Duration::ZERO).await.unwrap();
    });
}

#[test]
fn nop_completes_with_zero() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let id = r.submit(Op::Nop).expect("submit nop");
        assert_eq!(wait_one(&r, id).await.result, 0);
    });
}

#[test]
fn transient_accept_errors_are_retryable() {
    for errno in [
        libc::ECONNABORTED,
        libc::EMFILE,
        libc::ENFILE,
        libc::ENOBUFS,
        libc::ENOMEM,
        libc::EAGAIN,
        libc::EINTR,
    ] {
        assert!(crate::accept_retryable(-errno), "{errno} should re-arm");
    }
    for errno in [libc::EBADF, libc::EINVAL, libc::ENOTSOCK, libc::EOPNOTSUPP] {
        assert!(!crate::accept_retryable(-errno), "{errno} is fatal");
    }
}

#[test]
fn wait_sleeps_when_the_ring_is_idle() {
    use std::os::unix::io::AsRawFd;

    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let arena = r.register_arena(4096, 4).expect("recv arena");
        let _ = super::support::load_file_into_arena(&r, arena, b"hello").await;
        r.drain(&mut Vec::new());
        // An armed multishot recv that never produces data leaves the ring with
        // outstanding work but an empty completion queue — the state a stalled
        // peer leaves behind.
        let (sock, _peer) = std::os::unix::net::UnixStream::pair().expect("pair");
        let fd = sock.as_raw_fd();
        let recv = r
            .submit(Op::Recv {
                fd: crate::FdRef::raw(fd),
            })
            .expect("recv");
        r.watch_op(recv);
        for _ in 0..5 {
            let start = Instant::now();
            r.wait(Duration::from_millis(20)).await.expect("wait");
            assert!(
                start.elapsed() >= Duration::from_millis(15),
                "wait returned without sleeping: {:?}",
                start.elapsed()
            );
            let mut out = Vec::new();
            r.drain_fresh(&mut out);
            let _ = r.take_completion(recv);
        }
        r.unwatch_op(recv);
    });
}

#[test]
fn an_idle_reactor_wakes_when_a_completion_arrives() {
    use std::io::Write;
    use std::os::unix::io::AsRawFd;

    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let _arena = r.register_arena(4096, 4).expect("recv arena");
        let (sock, mut peer) = std::os::unix::net::UnixStream::pair().expect("pair");
        let recv = r
            .submit(Op::Recv {
                fd: crate::FdRef::raw(sock.as_raw_fd()),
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
            "an idle reactor slept through a completion for {:?}",
            start.elapsed()
        );
        r.unwatch_op(recv);
    });
}

#[test]
fn timeout_completes_with_etime() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let id = r
            .submit(Op::Timeout {
                duration: Duration::from_millis(30),
            })
            .expect("submit timeout");
        let start = Instant::now();
        let c = wait_one(&r, id).await;
        assert!(start.elapsed() >= Duration::from_millis(20));
        assert_eq!(c.result, -libc::ETIME);
    });
}

#[test]
fn cancel_aborts_an_in_flight_timeout() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let timeout_id = r
            .submit(Op::Timeout {
                duration: Duration::from_secs(30),
            })
            .expect("timeout");
        let cancel_id = r.submit(Op::Cancel { target: timeout_id }).expect("cancel");
        let cs = wait_all(&r, &[timeout_id, cancel_id]).await;
        let timeout_c = cs.iter().find(|c| c.op == timeout_id).unwrap();
        let cancel_c = cs.iter().find(|c| c.op == cancel_id).unwrap();
        assert_eq!(timeout_c.result, -libc::ECANCELED);
        assert!(cancel_c.result >= 0 || cancel_c.result == -libc::ENOENT);
    });
}
