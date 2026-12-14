use super::*;

/// A request body larger than one transmit slot is split across slots instead
/// of being rejected.
#[test]
pub(crate) fn large_post_body_spans_transmit_slots() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let expected = 40 * 1024usize;
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            let head_end = loop {
                let n = s.read(&mut chunk).expect("read head");
                assert!(n > 0, "client closed before the head");
                buf.extend_from_slice(&chunk[..n]);
                if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break at + 4;
                }
            };
            let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .expect("content-length")
                .trim()
                .parse::<usize>()
                .expect("length");
            while buf.len() < head_end + length {
                let n = s.read(&mut chunk).expect("read body");
                assert!(n > 0, "client closed mid-body");
                buf.extend_from_slice(&chunk[..n]);
            }
            assert_eq!(length, expected);
            let reply = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
            s.write_all(reply.as_bytes()).expect("head");
        });

        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url = format!("http://127.0.0.1:{}/upload", addr.port());
        let body = vec![b'x'; expected];
        let started = start_stream(&reactor, &FetchRequest::post(&url, body))
            .await
            .expect("start");
        assert_eq!(started.status, 200);

        let mut body = Vec::new();
        loop {
            let pulled = pull_stream(started.id).await.expect("pull");
            body.extend_from_slice(&joined(&reactor, &pulled.chunks));
            if pulled.done {
                break;
            }
        }
        assert_eq!(body, b"ok");
        server.join().expect("server join");
    });
}


/// Two one-shot requests in flight at once. Each awaits its own receive, and a
/// drain run by one of them must not throw away the other's completion — the
/// module loader fetches sibling modules this way, and a dropped completion used
/// to stall that request until its 30 s deadline.
#[test]
pub(crate) fn concurrent_requests_keep_each_others_completions() {
    run(async {
        let first = spawn_once_server(b"one", Duration::ZERO);
        let second = spawn_once_server(b"two", Duration::from_millis(50));
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url_a = format!("http://127.0.0.1:{}/a", first.port);
        let url_b = format!("http://127.0.0.1:{}/b", second.port);
        let (a, b) = tokio::join!(fetch(&reactor, &url_a), fetch(&reactor, &url_b));
        assert_eq!(a.expect("first body").body_bytes(&reactor), b"one");
        assert_eq!(b.expect("second body").body_bytes(&reactor), b"two");
        first.join();
        second.join();
    });
}


/// A server that answers exactly one request with `body`, after `delay`.
pub(crate) fn spawn_once_server(body: &'static [u8], delay: Duration) -> OnceServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("accept");
        let mut buf = [0u8; 1024];
        let _ = socket.read(&mut buf).expect("read request");
        std::thread::sleep(delay);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(head.as_bytes()).expect("head");
        socket.write_all(body).expect("body");
    });
    OnceServer {
        port,
        handle: Some(handle),
    }
}


impl OnceServer {
    pub(crate) fn join(mut self) {
        if let Some(handle) = self.handle.take() {
            handle.join().expect("server join");
        }
    }
}
