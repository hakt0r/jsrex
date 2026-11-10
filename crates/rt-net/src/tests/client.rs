use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::sse::SseSource;
use crate::{
    cancel_stream, fetch, pull_stream, serve, start_stream, Chunk, FetchRequest, ServeConfig,
};

use super::{run, SseHandler};

/// A streaming, content-length body arrives chunk by chunk: the first pull
/// returns the first half before the server has written the second, and the
/// chunks are zero-copy arena refs.
#[test]
fn streaming_content_length_arrives_incrementally() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).expect("read request");
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n")
                .expect("head");
            s.write_all(b"hello ").expect("first chunk");
            s.flush().expect("flush");
            std::thread::sleep(Duration::from_millis(300));
            s.write_all(b"world").expect("second chunk");
        });

        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url = format!("http://127.0.0.1:{}/stream", addr.port());
        let started = start_stream(&reactor, &FetchRequest::get(&url))
            .await
            .expect("start");
        assert_eq!(started.status, 200);

        let first_at = Instant::now();
        let first = pull_stream(started.id).await.expect("pull 1");
        assert!(!first.done, "body should not be complete yet");
        let elapsed = first_at.elapsed();
        assert!(
            elapsed < Duration::from_millis(280),
            "first chunk waited for the second: {elapsed:?}"
        );
        assert!(
            matches!(first.chunks.as_slice(), [Chunk::Ref(_)]),
            "expected a zero-copy ref"
        );

        let mut body = joined(&reactor, &first.chunks);
        let second = pull_stream(started.id).await.expect("pull 2");
        body.extend_from_slice(&joined(&reactor, &second.chunks));
        assert!(second.done, "body should complete on the second pull");
        assert_eq!(body, b"hello world");

        server.join().expect("server join");
    });
}

/// A chunked body is decoded across pulls and reassembles in order.
#[test]
fn streaming_chunked_reassembles() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).expect("read request");
            s.write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
            )
            .expect("head");
            s.write_all(b"6\r\nhello \r\n").expect("chunk 1");
            s.flush().expect("flush");
            std::thread::sleep(Duration::from_millis(150));
            s.write_all(b"5\r\nworld\r\n0\r\n\r\n").expect("chunk 2");
        });

        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url = format!("http://127.0.0.1:{}/chunks", addr.port());
        let started = start_stream(&reactor, &FetchRequest::get(&url))
            .await
            .expect("start");

        let mut body = Vec::new();
        let mut done = false;
        while !done {
            let pulled = pull_stream(started.id).await.expect("pull");
            body.extend_from_slice(&owned_only(&pulled.chunks));
            done = pulled.done;
        }
        assert_eq!(body, b"hello world");

        server.join().expect("server join");
    });
}

/// A body larger than one multishot-recv burst must keep flowing after the
/// kernel ends the receive with a final data CQE that does not carry `MORE`.
/// The client has to re-arm the recv, or every later pull waits out the timeout.
#[test]
fn streaming_large_body_survives_a_multishot_recv_termination() {
    run(async {
        const BODY: usize = 8 * 1024 * 1024;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).expect("read request");
            let head =
                format!("HTTP/1.1 200 OK\r\nContent-Length: {BODY}\r\nConnection: close\r\n\r\n");
            s.write_all(head.as_bytes()).expect("head");
            let chunk = vec![b'a'; 64 * 1024];
            let mut sent = 0;
            while sent < BODY {
                s.write_all(&chunk).expect("body");
                sent += chunk.len();
            }
        });

        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url = format!("http://127.0.0.1:{}/large", addr.port());
        let request = FetchRequest::get(&url).timeout(Duration::from_secs(10));
        let started = start_stream(&reactor, &request).await.expect("start");

        std::thread::sleep(Duration::from_millis(300));

        let mut body = Vec::with_capacity(BODY);
        let mut done = false;
        while !done {
            let pulled = pull_stream(started.id).await.expect("pull");
            body.extend_from_slice(&joined(&reactor, &pulled.chunks));
            done = pulled.done;
        }
        assert_eq!(body.len(), BODY, "the whole body must arrive");
        assert!(body.iter().all(|&b| b == b'a'), "body bytes must be intact");

        server.join().expect("server join");
    });
}

#[test]
fn cancelling_an_unknown_stream_is_a_noop() {
    cancel_stream(9_999);
}

fn joined(reactor: &Reactor, chunks: &[Chunk]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in chunks {
        match chunk {
            Chunk::Ref(r) => {
                let arena = reactor.arena(r.arena);
                out.extend_from_slice(&arena[r.offset as usize..(r.offset + r.len) as usize]);
                reactor.release(*r);
            }
            Chunk::Owned(bytes) => out.extend_from_slice(bytes),
        }
    }
    out
}

fn owned_only(chunks: &[Chunk]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in chunks {
        if let Chunk::Owned(bytes) = chunk {
            out.extend_from_slice(bytes);
        }
    }
    out
}

#[test]
fn fetch_round_trips_and_hands_back_an_arena_ref() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let n = s.read(&mut buf).expect("read request");
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = "pong";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            s.write_all(resp.as_bytes()).expect("write response");
            request
        });

        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url = format!("http://127.0.0.1:{}/ping?a=1", addr.port());
        let resp = fetch(&reactor, &url).await.expect("fetch");
        assert_eq!(resp.status, 200);
        assert!(resp.body_is_ref(), "body should be a zero-copy arena ref");
        assert_eq!(resp.body_slices(&reactor).concat(), b"pong");
        resp.release(&reactor);

        let request = server.join().expect("server join");
        assert!(
            request.starts_with("GET /ping?a=1 HTTP/1.1\r\n"),
            "{request}"
        );
        assert!(request.contains("Host: 127.0.0.1"), "{request}");
    });
}

#[test]
fn many_fetches_do_not_grow_the_arena_count() {
    run(async {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            for _ in 0..32 {
                let (mut s, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).expect("read request");
                s.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npong",
                )
                .expect("write response");
            }
        });

        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url = format!("http://127.0.0.1:{}/ping", addr.port());
        let mut baseline = None;
        for batch in 0..4 {
            let mut tasks = Vec::new();
            for _ in 0..8 {
                let reactor = Arc::clone(&reactor);
                let url = url.clone();
                tasks.push(tokio::spawn(async move {
                    let resp = fetch(&reactor, &url).await.expect("fetch");
                    assert_eq!(resp.body_bytes(&reactor), b"pong");
                    resp.release(&reactor);
                }));
            }
            for task in tasks {
                task.await.expect("fetch task");
            }
            let count = reactor.arena_count();
            let base = *baseline.get_or_insert(count);
            assert_eq!(count, base, "arena count grew after batch {batch}");
        }
        server.join().expect("server join");
    });
}

#[test]
fn fetch_resolves_a_hostname_through_the_resolver() {
    run(async {
        crate::dns::inject("jsrex.test", vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let n = s.read(&mut buf).expect("read request");
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = "named";
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            s.write_all(resp.as_bytes()).expect("write response");
            request
        });

        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let url = format!("http://jsrex.test:{}/named", addr.port());
        let resp = fetch(&reactor, &url).await.expect("fetch");
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body_bytes(&reactor), b"named");
        resp.release(&reactor);

        let request = server.join().expect("server join");
        assert!(request.contains("Host: jsrex.test"), "{request}");
    });
}

#[test]
fn sse_streams_signal_updates() {
    run(async {
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let mut signals = Signals::new();
        let payload = signals.alloc(String::from("first"));
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            SseHandler {
                source: SseSource::new(payload),
            },
        )
        .expect("serve");
        let addr = server.local_addr().expect("local addr");

        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let receiver = Arc::new(Mutex::new(Vec::<u8>::new()));
        let receiver_thread = Arc::clone(&receiver);
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).expect("connect");
            s.write_all(b"GET /events HTTP/1.1\r\nHost: x\r\nAccept: text/event-stream\r\n\r\n")
                .expect("write");
            let mut tmp = [0u8; 512];
            loop {
                match s.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        receiver_thread.lock().unwrap().extend_from_slice(&tmp[..n]);
                        let _ = tx.send(tmp[..n].to_vec());
                    }
                    Err(_) => break,
                }
            }
        });

        let seen = || String::from_utf8_lossy(&receiver.lock().unwrap()).to_string();

        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen().contains("data: first") && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            reactor.wait(Duration::from_millis(20)).await.expect("wait");
        }
        let text = seen();
        assert!(text.contains("content-type: text/event-stream"), "{text}");
        assert!(text.contains("data: first\n\n"), "{text}");

        signals.set(payload, String::from("second"));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen().contains("data: second") && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            reactor.wait(Duration::from_millis(20)).await.expect("wait");
        }
        assert!(seen().contains("data: second\n\n"), "{}", seen());
        assert_eq!(
            seen().matches("data: first").count(),
            1,
            "no duplicate events"
        );

        drop(server);
        let _ = client.join();
        let _ = rx;
    });
}

/// A request body larger than one transmit slot is split across slots instead
/// of being rejected.
#[test]
fn large_post_body_spans_transmit_slots() {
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
fn concurrent_requests_keep_each_others_completions() {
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
fn spawn_once_server(body: &'static [u8], delay: Duration) -> OnceServer {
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

struct OnceServer {
    port: u16,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl OnceServer {
    fn join(mut self) {
        if let Some(handle) = self.handle.take() {
            handle.join().expect("server join");
        }
    }
}
