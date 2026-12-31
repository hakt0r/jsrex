use std::io::{Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use io_uring::cqueue;

use super::support::{run, wait_all, wait_one};
use crate::{FdRef, Op, Reactor};

fn wait_stream(r: &Reactor, stream: &UnixStream, multishot: bool) -> crate::OpId {
    r.submit(Op::WaitFd {
        fd: FdRef::raw(stream.as_raw_fd()),
        events: i32::from(libc::POLLIN) as u32,
        multishot,
    })
    .expect("submit wait_fd")
}

#[test]
fn wait_fd_wakes_readable_and_hangup_without_consuming_bytes() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let (mut sock, mut peer) = UnixStream::pair().expect("socketpair");
        let id = wait_stream(&r, &sock, false);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            let _ = peer.write_all(b"x");
            let _ = peer.shutdown(std::net::Shutdown::Write);
        });
        let readable = wait_one(&r, id).await;
        assert_ne!(readable.result & i32::from(libc::POLLIN), 0, "revents = {}", readable.result);
        assert!(!cqueue::more(readable.flags), "one-shot must be terminal");
        let mut byte = [0u8; 1];
        sock.set_nonblocking(true).expect("nonblocking");
        sock.read_exact(&mut byte).expect("wait_fd must not consume payload");
        assert_eq!(byte, [b'x']);

        let id = wait_stream(&r, &sock, false);
        let hup = wait_one(&r, id).await;
        assert_ne!(hup.result & i32::from(libc::POLLHUP), 0, "revents = {}", hup.result);
    });
}

#[test]
fn multishot_wait_fd_stays_armed_and_cancel_aborts_it() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let (mut sock, mut peer) = UnixStream::pair().expect("socketpair");
        let id = wait_stream(&r, &sock, true);
        let mut byte = [0u8; 1];

        peer.write_all(b"a").expect("write 1");
        let first = wait_one(&r, id).await;
        assert_ne!(first.result & i32::from(libc::POLLIN), 0);
        assert!(cqueue::more(first.flags), "multishot must stay armed");
        sock.read_exact(&mut byte).expect("read 1");
        peer.write_all(b"b").expect("write 2");
        let second = wait_one(&r, id).await;
        assert_ne!(second.result & i32::from(libc::POLLIN), 0);
        assert!(cqueue::more(second.flags), "multishot must stay armed");
        sock.read_exact(&mut byte).expect("read 2");

        let cancel = r.submit(Op::Cancel { target: id }).expect("cancel");
        let done = wait_all(&r, &[id, cancel]).await;
        let terminal = done.iter().find(|c| c.op == id).expect("terminal");
        assert_eq!(terminal.result, -libc::ECANCELED);
        assert!(!cqueue::more(terminal.flags));
    });
}

#[test]
fn several_wait_fd_ops_complete_independently() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let (sock_a, mut peer_a) = UnixStream::pair().expect("socketpair a");
        let (sock_b, mut peer_b) = UnixStream::pair().expect("socketpair b");
        let id_a = wait_stream(&r, &sock_a, false);
        let id_b = wait_stream(&r, &sock_b, false);

        peer_b.write_all(b"b").expect("write b");
        let first = wait_one(&r, id_b).await;
        assert_ne!(first.result & i32::from(libc::POLLIN), 0);
        let mut drained = Vec::new();
        r.drain(&mut drained);
        assert!(!drained.iter().any(|c| c.op == id_a), "a is still idle");

        peer_a.write_all(b"a").expect("write a");
        let second = wait_one(&r, id_a).await;
        assert_ne!(second.result & i32::from(libc::POLLIN), 0);
    });
}
