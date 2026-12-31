use std::io::{Read, Write};
use std::mem::{size_of, zeroed};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::time::Duration;

use rt_ring::Reactor;

use super::{run, temp_path};
use crate::unix::{UnixAddress, UnixSocket};

fn pipe() -> (RawFd, RawFd) {
    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    (fds[0], fds[1])
}

fn recv_with_fds(fd: RawFd) -> (Vec<u8>, Vec<RawFd>) {
    let mut data = [0u8; 256];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    let mut control = [0u64; 32];
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = size_of::<[u64; 32]>();
    let n = unsafe {
        libc::recvmsg(
            fd,
            &mut msg,
            libc::MSG_CMSG_CLOEXEC | libc::MSG_WAITALL,
        )
    };
    assert!(n > 0, "recvmsg failed");
    let mut fds = Vec::new();
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize)
                    / size_of::<RawFd>();
                for index in 0..count {
                    let mut received: RawFd = -1;
                    std::ptr::copy_nonoverlapping(
                        libc::CMSG_DATA(cmsg).add(index * size_of::<RawFd>()),
                        (&mut received as *mut RawFd).cast::<u8>(),
                        size_of::<RawFd>(),
                    );
                    if received >= 0 {
                        fds.push(received);
                    }
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    (data[..n as usize].to_vec(), fds)
}

fn send_with_fd(fd: RawFd, bytes: &[u8], pass: RawFd) {
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr() as *mut libc::c_void,
        iov_len: bytes.len(),
    };
    let mut control = [0u64; 4];
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as usize;
    unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as usize;
        std::ptr::copy_nonoverlapping(
            (&pass as *const RawFd).cast::<u8>(),
            libc::CMSG_DATA(cmsg),
            size_of::<RawFd>(),
        );
        let n = libc::sendmsg(fd, &msg, libc::MSG_NOSIGNAL);
        assert_eq!(n, bytes.len() as isize);
    }
}

#[test]
fn unix_socket_round_trips_bytes_and_descriptors() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("unix.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let mut client = UnixSocket::connect(
            Arc::clone(&reactor),
            &UnixAddress::Path(path.to_string_lossy().into_owned()),
        )
        .await
        .expect("connect");
        let (server, _) = listener.accept().expect("accept");

        let (read_end, write_end) = pipe();
        let payload = b"hello unix";
        assert_eq!(
            client
                .send_msg(payload, &[read_end], None)
                .await
                .expect("send_msg"),
            payload.len()
        );
        let (got, fds) = recv_with_fds(server.as_raw_fd());
        assert_eq!(got, payload);
        assert_eq!(fds.len(), 1);

        assert_eq!(unsafe { libc::write(write_end, b"ok".as_ptr().cast(), 2) }, 2);
        let mut seen = [0u8; 2];
        assert_eq!(
            unsafe { libc::read(fds[0], seen.as_mut_ptr().cast(), 2) },
            2
        );
        assert_eq!(&seen, b"ok");

        send_with_fd(server.as_raw_fd(), b"reply", write_end);
        let message = client
            .recv_msg(None)
            .await
            .expect("recv_msg")
            .expect("a message");
        let arena = reactor.arena(message.data.arena);
        let bytes = &arena[message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"reply");
        assert_eq!(message.fds.len(), 1);
        reactor.release(message.data);

        client.close().await;
        drop(client);
        for fd in [read_end, write_end, fds[0]] {
            unsafe { libc::close(fd) };
        }
        drop(server);
        drop(listener);
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn unix_socket_connects_to_an_abstract_name() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let name = format!("jsrex-test-{}-{}", std::process::id(), "abstract");
        let fd = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
                0,
            )
        };
        assert!(fd >= 0);
        let mut sa: libc::sockaddr_un = unsafe { zeroed() };
        sa.sun_family = libc::AF_UNIX as u16;
        sa.sun_path[0] = 0;
        for (index, byte) in name.as_bytes().iter().enumerate() {
            sa.sun_path[index + 1] = *byte as libc::c_char;
        }
        let len = 2 + 1 + name.len();
        assert_eq!(
            unsafe { libc::bind(fd, (&sa as *const libc::sockaddr_un).cast(), len as u32) },
            0
        );
        assert_eq!(unsafe { libc::listen(fd, 8) }, 0);

        let mut client = UnixSocket::connect(
            Arc::clone(&reactor),
            &UnixAddress::Abstract(name.clone()),
        )
        .await
        .expect("connect abstract");
        let accepted = unsafe { libc::accept4(fd, std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_CLOEXEC) };
        assert!(accepted >= 0);

        assert_eq!(
            client
                .send_msg(b"abstract", &[], Some(std::time::Instant::now() + Duration::from_secs(1)))
                .await
                .expect("send"),
            8
        );
        let mut buf = [0u8; 8];
        let n = unsafe { libc::recv(accepted, buf.as_mut_ptr().cast(), buf.len(), libc::MSG_WAITALL) };
        assert_eq!(&buf[..n as usize], b"abstract");

        client.close().await;
        unsafe {
            libc::close(accepted);
            libc::close(fd);
        }
    });
}

#[test]
fn unix_socket_sends_more_than_one_transmit_slot() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("unix-large.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let mut client = UnixSocket::connect(
            Arc::clone(&reactor),
            &UnixAddress::Path(path.to_string_lossy().into_owned()),
        )
        .await
        .expect("connect");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut received = vec![0u8; 150_000];
            stream.read_exact(&mut received).expect("read large");
            assert!(received.iter().all(|byte| *byte == 0x5a));
            stream.write_all(b"ok").expect("ack");
        });
        let payload = vec![0x5au8; 150_000];
        assert_eq!(
            client
                .send_msg(&payload, &[], Some(std::time::Instant::now() + Duration::from_secs(2)))
                .await
                .expect("send large"),
            payload.len()
        );
        let message = client
            .recv_msg(Some(std::time::Instant::now() + Duration::from_secs(2)))
            .await
            .expect("recv ack")
            .expect("ack message");
        let arena = reactor.arena(message.data.arena);
        let bytes = &arena[message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"ok");
        reactor.release(message.data);
        client.close().await;
        server.join().expect("server thread");
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn timeout_leaves_the_socket_usable() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("unix-timeout.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        let mut client = UnixSocket::connect(
            Arc::clone(&reactor),
            &UnixAddress::Path(path.to_string_lossy().into_owned()),
        )
        .await
        .expect("connect");
        let (mut server, _) = listener.accept().expect("accept");

        let deadline = Some(std::time::Instant::now() + Duration::from_millis(10));
        let error = client.recv_msg(deadline).await.expect_err("timed out");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);

        server.write_all(b"after").expect("write");
        let message = client
            .recv_msg(Some(std::time::Instant::now() + Duration::from_secs(1)))
            .await
            .expect("recv")
            .expect("message");
        let arena = reactor.arena(message.data.arena);
        let bytes = &arena[message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"after");
        reactor.release(message.data);
        client.close().await;
        let _ = std::fs::remove_file(&path);
    });
}
