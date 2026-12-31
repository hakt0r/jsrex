use std::os::unix::io::{FromRawFd, IntoRawFd, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::Reactor;

use super::{run, temp_path};
use crate::stream::StreamListener;
use crate::unix::{UnixAddress, UnixDatagram, UnixSocket};

fn now_plus(ms: u64) -> Option<Instant> {
    Some(Instant::now() + Duration::from_millis(ms))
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
