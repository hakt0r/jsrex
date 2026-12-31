use std::os::unix::io::{AsRawFd, RawFd};

use super::support::{run, wait_all, wait_one};
use crate::net::socketpair;
use crate::{
    BufRef, FdRef, Op, Reactor, RECVMSG_FD_CONTROL_LEN, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN,
};

const RECV_SLOT: usize = 65_536
    + RECVMSG_HEADER_LEN as usize
    + RECVMSG_NAME_LEN as usize
    + RECVMSG_FD_CONTROL_LEN;

fn pipe() -> (RawFd, RawFd) {
    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    (fds[0], fds[1])
}

#[test]
fn sendmsg_and_recvmsg_pass_descriptors_over_a_unix_stream() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        r.ensure_fd_recv_arena(RECV_SLOT, 4)
            .expect("fd recv group");
        let (client, server) = socketpair().expect("socketpair");
        let (read_end, write_end) = pipe();

        let recv = r
            .submit(Op::RecvMsgFd {
                fd: FdRef::raw(server.as_raw_fd()),
                empty_ok: false,
            })
            .expect("recvmsg");

        let payload = b"hello with a descriptor";
        let ext = r.register_external(payload.as_ptr(), payload.len());
        let send = r
            .submit(Op::SendMsgFd {
                fd: FdRef::raw(client.as_raw_fd()),
                buf: BufRef {
                    arena: ext,
                    offset: 0,
                    len: payload.len() as u32,
                },
                fds: vec![read_end],
            })
            .expect("sendmsg");

        let done = wait_all(&r, &[recv, send]).await;
        let sent = done.iter().find(|c| c.op == send).expect("send completion");
        assert_eq!(sent.result, payload.len() as i32);

        let messages = r.take_refs_fds(recv);
        assert_eq!(messages.len(), 1, "one recvmsg => one message");
        let (buf, fds) = &messages[0];
        let seen = &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize];
        assert_eq!(seen, payload);
        assert_eq!(fds.len(), 1, "one descriptor arrived");
        assert_ne!(fds[0].as_raw_fd(), read_end);
        r.release(*buf);

        let bytes = b"through the pipe";
        let n = unsafe { libc::write(write_end, bytes.as_ptr().cast(), bytes.len()) };
        assert_eq!(n, bytes.len() as isize);
        let mut got = [0u8; 32];
        let n = unsafe { libc::read(fds[0].as_raw_fd(), got.as_mut_ptr().cast(), got.len()) };
        assert_eq!(&got[..n as usize], bytes);

        let _ = r.submit(Op::Cancel { target: recv });
        r.unregister_external(ext);
        unsafe {
            libc::close(read_end);
            libc::close(write_end);
        }
    });
}

#[test]
fn recvmsg_terminates_at_peer_close() {
    run(async {
        let r = Reactor::new(64).expect("reactor");
        r.ensure_fd_recv_arena(RECV_SLOT, 4)
            .expect("fd recv group");
        let (client, server) = socketpair().expect("socketpair");
        let recv = r
            .submit(Op::RecvMsgFd {
                fd: FdRef::raw(server.as_raw_fd()),
                empty_ok: false,
            })
            .expect("recvmsg");
        drop(client);
        let completion = wait_one(&r, recv).await;
        assert_eq!(completion.result, 0, "EOF is a zero-length completion");
        assert!(r.take_refs_fds(recv).is_empty());
    });
}
