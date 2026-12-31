use std::os::unix::io::{FromRawFd, IntoRawFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::Reactor;

use super::{run, temp_path};
use crate::cancel::CancelToken;
use crate::stream::StreamListener;
use crate::unix::{UnixAddress, UnixDatagram, UnixSocket};

fn now_plus(ms: u64) -> Option<Instant> {
    Some(Instant::now() + Duration::from_millis(ms))
}

fn readable_within(fd: std::os::unix::io::RawFd, ms: i32) -> bool {
    let mut pollfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pollfd` is a valid single-entry poll array.
    let result = unsafe { libc::poll(&mut pollfd, 1, ms) };
    result > 0 && pollfd.revents & libc::POLLIN != 0
}

#[test]
fn empty_try_recv_leaves_the_kernel_fd_readable() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("try-ready.sock");
        let address = UnixAddress::Path(path.to_string_lossy().into_owned());
        let mut listener =
            StreamListener::bind_unix(Arc::clone(&reactor), &address, 16, Some(0o600))
                .expect("bind unix listener");
        let mut client = UnixSocket::connect(Arc::clone(&reactor), &address)
            .await
            .expect("connect");
        let mut server = listener
            .accept(now_plus(1000), false)
            .await
            .expect("accept")
            .expect("a connection");
        assert!(server.recv_msg_try().await.expect("try empty").is_none());
        client
            .send_msg(b"after-empty", &[], now_plus(1000))
            .await
            .expect("send");
        assert!(
            readable_within(server.local_fd().expect("fd"), 100),
            "an empty nonblocking recv must not arm a receive that steals readiness"
        );
        let message = server
            .recv_msg_try()
            .await
            .expect("try data")
            .expect("a message");
        let arena = reactor.arena(message.data.arena);
        let bytes = &arena
            [message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"after-empty");
        reactor.release(message.data);
        client.close().await;
        server.close().await;
        listener.close().await;
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn empty_dgram_try_recv_leaves_the_kernel_fd_readable() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("dgram-try-ready.sock");
        let address = UnixAddress::Path(path.to_string_lossy().into_owned());
        let mut receiver =
            UnixDatagram::bind(Arc::clone(&reactor), &address, Some(0o600), false)
                .expect("bind receiver");
        let mut sender = UnixDatagram::bind(
            Arc::clone(&reactor),
            &UnixAddress::Abstract(format!("jsrex-dgram-try-{}", std::process::id())),
            None,
            false,
        )
        .expect("bind sender");
        assert!(
            receiver
                .recv_from(now_plus(1000), true)
                .await
                .expect("try empty")
                .is_none()
        );
        sender
            .send_to(b"dgram", &address, now_plus(1000))
            .await
            .expect("send");
        assert!(
            readable_within(receiver.local_fd().expect("fd"), 100),
            "an empty nonblocking datagram recv must not steal readiness"
        );
        let message = receiver
            .recv_from(now_plus(1000), true)
            .await
            .expect("try data")
            .expect("a datagram");
        let arena = reactor.arena(message.data.arena);
        let bytes = &arena
            [message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"dgram");
        reactor.release(message.data);
        receiver.close().await;
        sender.close().await;
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn unix_listener_accepts_stream_with_peer_cred_and_try_recv() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("raw-listener.sock");
        let address = UnixAddress::Path(path.to_string_lossy().into_owned());
        let mut listener =
            StreamListener::bind_unix(Arc::clone(&reactor), &address, 16, Some(0o600))
                .expect("bind unix listener");
        let mut client = UnixSocket::connect(Arc::clone(&reactor), &address)
            .await
            .expect("connect");
        let mut server = listener
            .accept(now_plus(1000), false)
            .await
            .expect("accept")
            .expect("a connection");

        let cred = server.peer_cred().expect("peer cred");
        assert_eq!(cred.pid, std::process::id() as i32);
        assert_eq!(cred.uid, unsafe { libc::getuid() });
        assert_eq!(cred.gid, unsafe { libc::getgid() });
        assert!(server.peer_addr().expect("peer addr").is_none());

        assert!(
            server.recv_msg_try().await.expect("try empty").is_none(),
            "nothing queued yet"
        );
        client
            .send_msg(b"nonblocking", &[], now_plus(1000))
            .await
            .expect("send");
        let message = server
            .recv_msg_try()
            .await
            .expect("try data")
            .expect("a message");
        let arena = reactor.arena(message.data.arena);
        let bytes = &arena
            [message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"nonblocking");
        reactor.release(message.data);

        client.close().await;
        server.close().await;
        listener.close().await;
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn listener_accept_timeout_leaves_it_usable_and_eof_reads_null() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("raw-timeout.sock");
        let address = UnixAddress::Path(path.to_string_lossy().into_owned());
        let mut listener =
            StreamListener::bind_unix(Arc::clone(&reactor), &address, 16, None)
                .expect("bind unix listener");

        let error = listener
            .accept(now_plus(20), false)
            .await
            .err()
            .expect("accept timed out");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);

        let client = UnixSocket::connect(Arc::clone(&reactor), &address)
            .await
            .expect("connect after timeout");
        let mut server = listener
            .accept(now_plus(1000), false)
            .await
            .expect("accept")
            .expect("a connection");
        drop(client);
        let eof = server.recv_msg(now_plus(1000)).await.expect("eof read");
        assert!(eof.is_none(), "peer close is EOF");
        server.close().await;
        listener.close().await;
        let _ = std::fs::remove_file(&path);
    });
}

#[test]
fn tcp_listener_adopts_an_inherited_fd_and_sets_nodelay() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let std_listener =
            std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind tcp");
        let addr = std_listener.local_addr().expect("local addr");
        let raw = std_listener.into_raw_fd();
        // SAFETY: `into_raw_fd` transfers ownership of the listening descriptor.
        let owned = unsafe { OwnedFd::from_raw_fd(raw) };
        let mut listener =
            StreamListener::from_fd(Arc::clone(&reactor), owned).expect("adopt listener");
        assert_eq!(
            listener.local_tcp_addr().map(|a| a.port()),
            Some(addr.port())
        );

        let client = std::thread::spawn(move || std::net::TcpStream::connect(addr).expect("connect"));
        let mut server = listener
            .accept(now_plus(1000), false)
            .await
            .expect("accept")
            .expect("a connection");
        server.set_nodelay(true).expect("nodelay");
        let _ = client.join();
        server.close().await;
        listener.close().await;
    });
}

#[test]
fn tcp_client_connect_round_trips_and_cancels() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut listener = StreamListener::bind_tcp(
            Arc::clone(&reactor),
            "127.0.0.1:0".parse().expect("addr"),
            16,
            false,
        )
        .expect("bind tcp listener");
        let addr = listener.local_tcp_addr().expect("listener addr");

        let mut client = UnixSocket::connect_tcp(Arc::clone(&reactor), addr, now_plus(1000), None)
            .await
            .expect("tcp connect");
        let mut server = listener
            .accept(now_plus(1000), false)
            .await
            .expect("accept")
            .expect("a connection");
        client.set_nodelay(true).expect("nodelay");
        let peer = server
            .peer_addr()
            .expect("peer addr")
            .expect("tcp peer addr");
        assert_eq!(peer.ip().to_string(), "127.0.0.1");
        assert!(peer.port() > 0);

        client
            .send_msg(b"ping", &[], now_plus(1000))
            .await
            .expect("send");
        let message = server
            .recv_msg(now_plus(1000))
            .await
            .expect("recv")
            .expect("a message");
        let arena = reactor.arena(message.data.arena);
        let bytes = &arena
            [message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"ping");
        reactor.release(message.data);

        server
            .send_msg(b"pong", &[], now_plus(1000))
            .await
            .expect("send reply");
        let back = client
            .recv_msg(now_plus(1000))
            .await
            .expect("recv reply")
            .expect("reply");
        let arena = reactor.arena(back.data.arena);
        let bytes =
            &arena[back.data.offset as usize..(back.data.offset + back.data.len) as usize];
        assert_eq!(bytes, b"pong");
        reactor.release(back.data);

        let timeout = client
            .recv_msg(now_plus(20))
            .await
            .err()
            .expect("recv timed out");
        assert_eq!(timeout.kind(), std::io::ErrorKind::TimedOut);

        server.close().await;
        assert!(
            client
                .recv_msg(now_plus(1000))
                .await
                .expect("eof read")
                .is_none(),
            "peer close is EOF"
        );
        client.close().await;

        let token = CancelToken::new();
        token.cancel();
        let cancelled = UnixSocket::connect_tcp(
            Arc::clone(&reactor),
            addr,
            now_plus(1000),
            Some(token),
        )
        .await
        .err()
        .expect("cancelled connect");
        assert_eq!(cancelled.kind(), std::io::ErrorKind::Interrupted);

        listener.close().await;
        let refused = UnixSocket::connect_tcp(Arc::clone(&reactor), addr, now_plus(1000), None)
            .await
            .err()
            .expect("connect to closed listener");
        assert_eq!(refused.raw_os_error(), Some(libc::ECONNREFUSED));
    });
}

#[test]
fn unix_datagram_round_trips_path_abstract_source_and_cred() {
    run(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let path = temp_path("raw-dgram.sock");
        let path_addr = UnixAddress::Path(path.to_string_lossy().into_owned());
        let name = format!("jsrex-dgram-{}", std::process::id());
        let abstract_addr = UnixAddress::Abstract(name.clone());
        let mut receiver =
            UnixDatagram::bind(Arc::clone(&reactor), &path_addr, Some(0o600), true)
                .expect("bind receiver");
        let mut sender =
            UnixDatagram::bind(Arc::clone(&reactor), &abstract_addr, None, false)
                .expect("bind sender");

        assert!(
            receiver
                .recv_from(now_plus(1000), true)
                .await
                .expect("try empty")
                .is_none(),
            "nothing queued yet"
        );
        sender
            .send_to(b"ping", &path_addr, now_plus(1000))
            .await
            .expect("send");
        let message = receiver
            .recv_from(now_plus(1000), false)
            .await
            .expect("recv")
            .expect("a datagram");
        let arena = reactor.arena(message.data.arena);
        let bytes =
            &arena[message.data.offset as usize..(message.data.offset + message.data.len) as usize];
        assert_eq!(bytes, b"ping");
        assert_eq!(message.from, Some(UnixAddress::Abstract(name)));
        let cred = message.cred.expect("credentials when SO_PASSCRED is set");
        assert_eq!(cred.pid, std::process::id() as i32);
        assert_eq!(cred.uid, unsafe { libc::getuid() });
        assert_eq!(cred.gid, unsafe { libc::getgid() });
        reactor.release(message.data);

        receiver.close().await;
        sender.close().await;
        let _ = std::fs::remove_file(&path);
    });
}
