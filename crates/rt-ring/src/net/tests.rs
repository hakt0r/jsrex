use super::*;
use std::os::unix::io::AsRawFd;
use std::time::{Duration, Instant};

fn connect(addr: SocketAddr) -> RawFd {
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    assert!(fd >= 0);
    let sa = sockaddr_bytes(addr);
    let rc = unsafe { libc::connect(fd, sa.as_ptr().cast(), sa.len() as libc::socklen_t) };
    assert_eq!(rc, 0, "connect failed");
    fd
}

/// Try to accept one connection from `listener` without blocking. A pool sweep
/// must not spend a per-listener wait: one idle listener would stall every later
/// one, so the caller's own deadline drives the retry.
fn try_accept(listener: RawFd) -> Option<RawFd> {
    let fd = unsafe {
        libc::accept4(
            listener,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            libc::SOCK_CLOEXEC,
        )
    };
    if fd >= 0 {
        return Some(fd);
    }
    let e = last_err();
    if e.kind() != io::ErrorKind::WouldBlock {
        panic!("accept failed: {e}");
    }
    None
}

#[test]
fn listener_pool_binds_one_port_and_accepts_across_the_group() {
    let pool = ListenerPool::bind_ephemeral(4, 128).expect("bind pool");
    assert_eq!(pool.len(), 4);
    let addr = pool.local_addr();
    assert_ne!(addr.port(), 0);

    // Every listener is bound to the same port and accepts.
    let mut clients = Vec::new();
    for _ in 0..16 {
        clients.push(connect(addr));
    }
    let mut accepted = 0usize;
    let deadline = Instant::now() + Duration::from_secs(3);
    while accepted < 16 && Instant::now() < deadline {
        for fd in pool.fds() {
            while let Some(c) = try_accept(fd) {
                accepted += 1;
                unsafe { libc::close(c) };
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(accepted, 16, "the pool accepted every connection");
    for c in clients {
        unsafe { libc::close(c) };
    }
}

#[test]
fn reuseport_second_listener_on_same_port_succeeds() {
    let a = listen_reuseport(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), 64).unwrap();
    let addr = local_addr(a).unwrap();
    // Without SO_REUSEPORT this second bind would fail with EADDRINUSE.
    let b = listen_reuseport(addr, 64).expect("second reuseport listener");
    assert_eq!(local_addr(a).unwrap().port(), local_addr(b).unwrap().port());
    unsafe {
        libc::close(a);
        libc::close(b);
    }
}

#[test]
fn descriptors_pass_over_a_socketpair() {
    // A pipe stands in for any fd we might hand off (a socket, a TLS stream,
    // a file).
    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    let (read_end, write_end) = (fds[0], fds[1]);

    let (a, b) = socketpair().expect("socketpair");
    send_fd(a.as_raw_fd(), read_end).expect("send_fd");

    let received = recv_fd(b.as_raw_fd())
        .expect("recv_fd")
        .expect("a descriptor");
    // We now hold a duplicate of the pipe's read end; the sender's is dropped.
    unsafe { libc::close(read_end) };

    let payload = b"through the pipe";
    let n = unsafe { libc::write(write_end, payload.as_ptr().cast(), payload.len()) };
    assert_eq!(n, payload.len() as isize);

    let mut buf = [0u8; 32];
    let n = unsafe { libc::read(received.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
    assert_eq!(&buf[..n as usize], payload);

    unsafe {
        libc::close(write_end);
    }
}

#[test]
fn recv_fd_is_none_when_nothing_is_queued() {
    let (a, b) = socketpair().expect("socketpair");
    assert!(recv_fd(a.as_raw_fd()).expect("recv").is_none());
    drop(b);
    // Peer closed: still `None`, not an error.
    assert!(recv_fd(a.as_raw_fd()).expect("recv after close").is_none());
}

#[test]
fn named_handoff_channel_tracks_descriptors() {
    let name = format!("rt-ring-handoff-{}", std::process::id());
    handoff::open(&name).expect("open channel");
    assert!(handoff::exists(&name));
    assert!(handoff::recv(&name).expect("empty recv").is_none());

    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), 0) }, 0);
    handoff::send(&name, fds[0]).expect("send fd");
    let got = handoff::recv(&name).expect("recv").expect("a descriptor");
    assert!(got.as_raw_fd() >= 0);
    unsafe {
        libc::close(fds[0]);
        libc::close(fds[1]);
    }
    assert!(handoff::close(&name));
    assert!(!handoff::exists(&name));
}

/// The accept→handoff→serve foundation: one thread accepts a TCP connection
/// and passes the *connected socket* to another thread (the worker) over
/// `SCM_RIGHTS`; the worker reads the request and writes the response, and the
/// client sees it. This is the path a runtime uses to move a live TCP (or, in
/// time, TLS-wrapped) socket into a worker.
#[test]
fn accepted_socket_is_passed_to_a_worker_thread_and_served() {
    let listener =
        listen_reuseport(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), 64).expect("listen");
    let addr = local_addr(listener).expect("addr");
    let (acceptor_end, worker_end) = socketpair().expect("socketpair");

    let worker = std::thread::spawn(move || {
        let conn = {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Some(fd) = recv_fd(worker_end.as_raw_fd()).expect("recv_fd") {
                    break fd;
                }
                assert!(Instant::now() < deadline, "worker never received a socket");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let mut buf = [0u8; 256];
        let n = unsafe { libc::read(conn.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        assert!(n > 0, "worker read the request");
        let body = b"hello";
        let resp = b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello";
        let m = unsafe { libc::write(conn.as_raw_fd(), resp.as_ptr().cast(), resp.len()) };
        assert_eq!(
            m,
            resp.len() as isize,
            "worker wrote the response ({body:?})"
        );
        String::from_utf8_lossy(&buf[..n as usize]).into_owned()
    });

    let client = connect(addr);
    let request = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    assert_eq!(
        unsafe { libc::write(client, request.as_ptr().cast(), request.len()) },
        request.len() as isize
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    let conn = loop {
        if let Some(conn) = try_accept(listener) {
            break conn;
        }
        assert!(Instant::now() < deadline, "accept failed");
        std::thread::sleep(Duration::from_millis(1));
    };
    send_fd(acceptor_end.as_raw_fd(), conn).expect("hand off socket");
    // Our copy is no longer needed; the worker owns its own descriptor.
    unsafe { libc::close(conn) };

    let mut buf = [0u8; 512];
    let n = unsafe { libc::read(client, buf.as_mut_ptr().cast(), buf.len()) };
    assert!(n > 0, "client read the response");
    let text = String::from_utf8_lossy(&buf[..n as usize]);
    assert!(text.contains("200 OK") && text.ends_with("hello"), "{text}");

    let seen = worker.join().expect("worker join");
    assert!(seen.starts_with("GET / HTTP/1.1"), "worker saw: {seen}");
    unsafe {
        libc::close(client);
        libc::close(listener);
    }
}
