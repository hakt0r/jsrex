use std::mem::{size_of, zeroed};
use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::net::UnixListener;

use super::super::support::{run_bounded, unique_dir};

fn pipe() -> (RawFd, RawFd) {
    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    (fds[0], fds[1])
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

fn recv_with_fd(fd: RawFd) -> (Vec<u8>, Vec<RawFd>) {
    let mut data = [0u8; 64];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    let mut control = [0u64; 16];
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = size_of::<[u64; 16]>();
    let n = unsafe { libc::recvmsg(fd, &mut msg, libc::MSG_CMSG_CLOEXEC) };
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

#[test]
fn unix_socket_surface_passes_bytes_and_descriptors() {
    let dir = unique_dir("unix-socket");
    let sock = dir.join("bus.sock");
    let listener = UnixListener::bind(&sock).expect("bind unix");
    let (read_end, write_end) = pipe();
    let server_path = sock.clone();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let fd = stream.as_raw_fd();
        send_with_fd(fd, b"ping", read_end);
        let (bytes, fds) = recv_with_fd(fd);
        assert_eq!(bytes, b"pong");
        assert_eq!(fds.len(), 1, "client must pass the descriptor back");
        assert_eq!(unsafe { libc::write(write_end, b"ok".as_ptr().cast(), 2) }, 2);
        let mut seen = [0u8; 2];
        assert_eq!(
            unsafe { libc::read(fds[0], seen.as_mut_ptr().cast(), 2) },
            2
        );
        assert_eq!(&seen, b"ok");
        for fd in [read_end, write_end, fds[0]] {
            unsafe { libc::close(fd) };
        }
        drop(stream);
        let _ = server_path;
    });

    let source = format!(
        r#"
import {{ unix }} from 'rt:net'

const sock = await unix.connect({{ path: {path} }})
const msg = await sock.recvmsg({{ timeout: 5000 }})
ok(msg !== null, 'recvmsg returned null')
eq(decode(msg.data), 'ping', 'received payload')
ok(msg.data !== null && msg.data.byteLength === 4, 'zero-copy payload view')
eq(msg.fds.length, 1, 'received one descriptor')
const sent = await sock.sendmsg('pong', [msg.fds[0]])
eq(sent, 4, 'sent bytes')
msg.data.release()
await sock.close()
console.log('unix-socket: ok')
"#,
        path = format!("{:?}", sock.to_string_lossy()),
    );
    run_bounded("unix-socket", &source);
    server.join().expect("server thread");
    let _ = std::fs::remove_dir_all(&dir);
}
