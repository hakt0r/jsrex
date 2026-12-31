use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

use io_uring::cqueue;

use super::support::{run, temp_path, wait_one};
use crate::{BufRef, FdRef, Op, Reactor};

#[test]
fn a_plain_arena_does_not_claim_the_recv_source() {
    let r = Reactor::new(64).expect("create reactor");
    let _plain = r.register_plain_arena(4096, 4).expect("plain arena");
    assert_eq!(r.recv_uses_buf_ring(), None, "a plain arena is not the recv source");
    let recv = r.ensure_recv_arena(2048, 4).expect("recv arena");
    assert_ne!(recv, 0, "statx is id 0; the recv arena is a user arena");
    assert_eq!(r.ensure_recv_arena(2048, 4).expect("recv arena"), recv);
    assert_eq!(r.recv_uses_buf_ring(), Some(true));
}

#[test]
fn recv_yields_bufref_and_release_rearms() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        assert_eq!(r.recv_uses_buf_ring(), None, "no arena yet");
        let arena = r.register_arena(4096, 8).expect("register arena");
        assert_eq!(
            r.recv_uses_buf_ring(),
            Some(true),
            "expected ring-mapped buf ring"
        );

        let (mut a, b) = UnixStream::pair().expect("socketpair");
        let recv_id = r
            .submit(Op::Recv {
                fd: FdRef::raw(b.as_raw_fd()),
            })
            .expect("submit recv");

        // First packet.
        a.write_all(b"hello-arena").expect("write 1");
        let c = wait_one(&r, recv_id).await;
        let refs = r.take_refs(recv_id);
        assert_eq!(refs.len(), 1, "one packet => one ref");
        let buf = refs[0];
        assert_eq!(buf.arena, arena, "ref names the registered arena");
        assert_eq!(
            &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize],
            b"hello-arena"
        );
        assert_eq!(c.result, 11);
        // BufRef is a plain copyable descriptor, not owned bytes.
        assert_eq!(std::mem::size_of::<BufRef>(), 12);

        // Release re-arms; a second packet still arrives.
        r.release(buf);
        a.write_all(b"second").expect("write 2");

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut second = None;
        while second.is_none() && Instant::now() < deadline {
            r.drain(&mut Vec::new());
            let refs = r.take_refs(recv_id);
            if let Some(b) = refs.into_iter().next() {
                second = Some(b);
            } else {
                r.wait(Duration::from_millis(200)).await.unwrap();
            }
        }
        let second = second.expect("second packet after release");
        assert_eq!(
            &r.arena(second.arena)[second.offset as usize..(second.offset + second.len) as usize],
            b"second"
        );
        r.release(second);
    });
}

#[test]
fn classic_recv_fallback_yields_bufref() {
    run(async {
        let r = Reactor::with_recv_source(64, false).expect("create reactor");
        let arena = r.register_arena(2048, 8).expect("register arena");
        assert_eq!(r.recv_uses_buf_ring(), Some(false), "expected classic");

        let (mut a, b) = UnixStream::pair().expect("socketpair");
        let recv_id = r
            .submit(Op::Recv {
                fd: FdRef::raw(b.as_raw_fd()),
            })
            .expect("recv");
        a.write_all(b"classic").expect("write");
        let _ = wait_one(&r, recv_id).await;
        let refs = r.take_refs(recv_id);
        assert_eq!(refs.len(), 1);
        let buf = refs[0];
        assert_eq!(buf.arena, arena);
        assert_eq!(
            &r.arena(buf.arena)[buf.offset as usize..(buf.offset + buf.len) as usize],
            b"classic"
        );
        r.release(buf);
    });
}

#[test]
fn multishot_accept_arms_across_completions() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let accept_id = r
            .submit(Op::Accept {
                fd: FdRef::raw(listener.as_raw_fd()),
                multishot: true,
                flags: 0,
            })
            .expect("accept");

        let c1 = std::net::TcpStream::connect(addr).expect("connect 1");
        let first = wait_one(&r, accept_id).await;
        assert!(first.result >= 0);
        assert!(cqueue::more(first.flags), "should stay armed");

        let c2 = std::net::TcpStream::connect(addr).expect("connect 2");
        let second = wait_one(&r, accept_id).await;
        assert!(second.result >= 0);
        drop(c1);
        drop(c2);
    });
}

#[test]
fn single_shot_accept_completes_once() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let accept_id = r
            .submit(Op::Accept {
                fd: FdRef::raw(listener.as_raw_fd()),
                multishot: false,
                flags: 0,
            })
            .expect("accept");
        let client = std::net::TcpStream::connect(addr).expect("connect");
        let c = wait_one(&r, accept_id).await;
        assert!(c.result >= 0);
        assert!(!cqueue::more(c.flags));
        drop(client);
    });
}

#[test]
fn connect_to_a_local_listener() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let client = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
        assert!(client >= 0);

        let sa = libc::sockaddr_in {
            sin_family: libc::AF_INET as u16,
            sin_port: addr.port().to_be(),
            sin_addr: libc::in_addr {
                s_addr: u32::from_ne_bytes(match addr.ip() {
                    std::net::IpAddr::V4(v4) => v4.octets(),
                    _ => unreachable!(),
                }),
            },
            sin_zero: [0; 8],
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&sa as *const libc::sockaddr_in).cast::<u8>(),
                std::mem::size_of::<libc::sockaddr_in>(),
            )
        };
        let id = r
            .submit(Op::Connect {
                fd: FdRef::raw(client),
                addr: bytes.to_vec(),
            })
            .expect("connect");
        assert_eq!(wait_one(&r, id).await.result, 0);
        unsafe { libc::close(client) };
    });
}

#[test]
fn unix_socket_connect() {
    run(async {
        let r = Reactor::new(64).expect("create reactor");
        let dir = temp_path("conn");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let sock = dir.join("s");
        let listener = UnixListener::bind(&sock).expect("bind unix");
        let client = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
        assert!(client >= 0);

        let mut sa: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        sa.sun_family = libc::AF_UNIX as u16;
        let path_bytes = sock.as_os_str().as_encoded_bytes();
        for (i, b) in path_bytes.iter().enumerate() {
            sa.sun_path[i] = *b as libc::c_char;
        }
        let len = (std::mem::size_of::<libc::sa_family_t>() + path_bytes.len() + 1) as u32;
        let bytes = unsafe {
            std::slice::from_raw_parts((&sa as *const libc::sockaddr_un).cast::<u8>(), len as usize)
        };
        let id = r
            .submit(Op::Connect {
                fd: FdRef::raw(client),
                addr: bytes.to_vec(),
            })
            .expect("connect");
        assert_eq!(wait_one(&r, id).await.result, 0);
        let (stream, _) = listener.accept().expect("accept");
        drop(stream);
        unsafe { libc::close(client) };
        drop(listener);
        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_dir(&dir);
    });
}
