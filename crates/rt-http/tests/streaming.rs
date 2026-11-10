//! End-to-end streaming response bodies: HTTP/1.1 chunked and HTTP/2 DATA.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use rt_http::StagedRequest;
use rt_http::{serve, BodySource, ResponseDescriptor, ServeConfig, Server};

struct Active {
    id: u32,
    chunks: VecDeque<Vec<u8>>,
    ended: bool,
}

fn run<F: std::future::Future>(f: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime");
    rt.block_on(f)
}

fn serve_stream(expected: usize, chunks: Vec<Vec<u8>>) -> (u16, JoinHandle<()>) {
    serve_stream_config(expected, chunks, ServeConfig::on_port(0).plaintext())
}

fn serve_stream_config(
    expected: usize,
    chunks: Vec<Vec<u8>>,
    config: ServeConfig,
) -> (u16, JoinHandle<()>) {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let mut server: Server =
                serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            port_tx
                .send(server.local_addr().expect("addr").port())
                .unwrap();

            let mut completions = Vec::new();
            let mut active: Vec<Active> = Vec::new();
            let mut handled = 0usize;
            let mut idle = 0usize;
            let deadline = Instant::now() + Duration::from_secs(10);

            while Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");

                let drained = server.dispatch();
                for _ in drained.requests {
                    if handled >= expected {
                        continue;
                    }
                    let id = server.stream_open(0);
                    let descriptor = ResponseDescriptor::streaming(
                        200,
                        vec![("content-type".to_string(), "text/plain".to_string())],
                        id,
                    );
                    server.respond(vec![Some(descriptor)]);
                    active.push(Active {
                        id,
                        chunks: chunks.iter().cloned().collect(),
                        ended: false,
                    });
                    handled += 1;
                }

                let mut still = Vec::new();
                for mut stream in active {
                    write_stream(&mut server, &mut stream);
                    if !(stream.ended && stream.chunks.is_empty()) {
                        still.push(stream);
                    }
                }
                active = still;

                if handled >= expected && active.is_empty() {
                    idle += 1;
                    if idle > 100 || (server.connection_count() == 0 && idle > 2) {
                        break;
                    }
                } else {
                    idle = 0;
                }
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
            }
        })
    });
    (port_rx.recv().expect("port"), handle)
}

fn write_stream(server: &mut Server, stream: &mut Active) {
    if stream.ended {
        return;
    }
    if let Some(front) = stream.chunks.front_mut() {
        let accepted = server.stream_write(0, stream.id, front, false);
        if accepted < 0 {
            stream.ended = true;
            return;
        }
        let accepted = accepted as usize;
        if accepted == front.len() {
            stream.chunks.pop_front();
        } else {
            *front = front[accepted..].to_vec();
        }
        return;
    }
    if server.stream_write(0, stream.id, b"", true) >= 0 {
        stream.ended = true;
    }
}

fn h1_get(addr: SocketAddr, path: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(addr).expect("h1 connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .expect("h1 write");
    let mut out = Vec::new();
    stream.read_to_end(&mut out).expect("h1 read");
    out
}

fn chunked_body(raw: &[u8]) -> Vec<u8> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("head end");
    let mut rest = &raw[split + 4..];
    let mut body = Vec::new();
    loop {
        let end = rest
            .windows(2)
            .position(|w| w == b"\r\n")
            .expect("chunk line");
        let size = usize::from_str_radix(std::str::from_utf8(&rest[..end]).expect("hex"), 16)
            .expect("chunk size");
        rest = &rest[end + 2..];
        if size == 0 {
            return body;
        }
        body.extend_from_slice(&rest[..size]);
        rest = &rest[size + 2..];
    }
}

#[test]
fn h1_streams_two_chunks_in_order_over_chunked_encoding() {
    let chunks = vec![b"first ".to_vec(), b"second".to_vec()];
    let (port, handle) = serve_stream(1, chunks);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let raw = h1_get(addr, "/stream");

    let head =
        String::from_utf8_lossy(&raw[..raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap()]);
    assert!(head.starts_with("HTTP/1.1 200"), "head: {head}");
    assert!(
        head.to_ascii_lowercase()
            .contains("transfer-encoding: chunked"),
        "head: {head}"
    );
    assert!(
        !head.to_ascii_lowercase().contains("content-length"),
        "head: {head}"
    );
    assert_eq!(chunked_body(&raw), b"first second");
    handle.join().unwrap();
}

#[test]
fn h1_large_stream_is_not_truncated() {
    let total = 200 * 1024;
    let chunks: Vec<Vec<u8>> = (0..5).map(|i| vec![b'a' + i as u8; total / 5]).collect();
    let (port, handle) = serve_stream(1, chunks);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let raw = h1_get(addr, "/large");
    assert_eq!(chunked_body(&raw).len(), total, "large body truncated");
    handle.join().unwrap();
}

#[test]
fn tls_h1_streams_when_http11_is_negotiated() {
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("cert");
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let config = ServeConfig::on_port(0).tls(cert_pem.clone().into_bytes(), key_pem.into_bytes());
    let (port, handle) = serve_stream_config(1, vec![b"tls ".to_vec(), b"stream".to_vec()], config);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));

    let client =
        rt_http::client_config_with_ca_pem_http1(cert_pem.as_bytes()).expect("client config");
    let server_name = rustls::pki_types::ServerName::try_from("localhost").expect("name");
    let tls = rustls::ClientConnection::new(client, server_name).expect("tls client");
    let mut stream = rustls::StreamOwned::new(tls, TcpStream::connect(addr).expect("connect"));
    stream
        .write_all(b"GET /tls-stream HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .expect("write");
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(ref e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("read: {e}"),
        }
    }

    let head =
        String::from_utf8_lossy(&raw[..raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap()]);
    assert!(head.starts_with("HTTP/1.1 200"), "head: {head}");
    assert!(
        head.to_ascii_lowercase()
            .contains("transfer-encoding: chunked"),
        "head: {head}"
    );
    assert_eq!(chunked_body(&raw), b"tls stream");
    handle.join().unwrap();
}

#[test]
fn h2_streams_data_frames_until_end_stream() {
    let chunks = vec![b"alpha".to_vec(), b"-beta".to_vec()];
    let (port, handle) = serve_stream(1, chunks);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));

    let body = run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let url = format!("http://127.0.0.1:{port}/h2-stream");
        let request = rt_net::FetchRequest::get(url);
        let response = rt_http::fetch_h2c(&reactor, &request, Some(addr))
            .await
            .expect("h2c fetch");
        assert_eq!(response.status, 200);
        response.body_bytes(&reactor)
    });
    assert_eq!(
        body,
        b"alpha-beta",
        "h2 body: {:?}",
        String::from_utf8_lossy(&body)
    );
    handle.join().unwrap();
}

#[test]
fn h1_chunked_upload_streams_under_backpressure() {
    let total = 512 * 1024;
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server: Server =
                serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            port_tx
                .send(server.local_addr().expect("addr").port())
                .unwrap();

            let mut completions = Vec::new();
            let mut active: Option<(u32, usize, usize)> = None;
            let mut staged: Vec<StagedRequest> = Vec::new();
            let mut done = false;
            let mut idle = 0usize;
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline && idle < 200 {
                idle = if done { idle + 1 } else { 0 };
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                for request in server.dispatch().requests {
                    if active.is_none() {
                        assert!(matches!(request.body, BodySource::Empty));
                        let id = request.body_stream.expect("a streamed body id");
                        active = Some((id, 0, 0));
                    }
                    staged.push(request);
                }
                if let Some((id, bytes, chunks)) = active {
                    let pull = server.request_pull(id);
                    let bytes = bytes + pull.chunks.iter().map(Vec::len).sum::<usize>();
                    let chunks = chunks + pull.chunks.len();
                    if pull.done {
                        server.respond(vec![Some(ResponseDescriptor {
                            status: 200,
                            headers: vec![("content-type".to_string(), "text/plain".to_string())],
                            body: format!("{bytes}:{chunks}").into_bytes(),
                            sse: false,
                            sse_cell: None,
                        })]);
                        active = None;
                        done = true;
                    } else {
                        assert!(!pull.cancelled, "upload cancelled unexpectedly");
                        active = Some((id, bytes, chunks));
                    }
                }
                reactor.wait(Duration::from_millis(1)).await.expect("wait");
            }
            assert!(done, "h1 upload did not finish");
            assert_eq!(staged.len(), 1);
            assert!(staged[0].body_stream.is_some());
            staged
        })
    });

    let port = port_rx.recv().expect("port");
    let mut stream = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    stream
        .write_all(
            b"POST /upload HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        )
        .expect("head");
    stream.flush().expect("flush head");
    std::thread::sleep(Duration::from_millis(20));

    let chunk = 32 * 1024;
    let mut left = total;
    while left > 0 {
        let n = chunk.min(left);
        stream
            .write_all(format!("{n:x}\r\n").as_bytes())
            .expect("chunk size");
        stream.write_all(&vec![b'x'; n]).expect("chunk body");
        stream.write_all(b"\r\n").expect("chunk tail");
        left -= n;
    }
    stream.write_all(b"0\r\n\r\n").expect("terminal chunk");
    stream.flush().expect("flush body");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("response");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response head end");
    let reply = String::from_utf8(raw[split + 4..].to_vec()).expect("utf8 reply");
    let (bytes, chunks) = reply.split_once(':').expect("byte:chunk reply");
    assert_eq!(bytes.parse::<usize>().expect("byte count"), total);
    assert!(
        chunks.parse::<usize>().expect("chunk count") > 1,
        "one pull saw everything"
    );
    handle.join().unwrap();
}

#[test]
fn h2_upload_streams_data_with_flow_control() {
    let body = vec![b'h'; 256 * 1024];
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server: Server =
                serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            port_tx
                .send(server.local_addr().expect("addr").port())
                .unwrap();

            let mut completions = Vec::new();
            let mut active: Option<(u32, usize)> = None;
            let mut seen_stream = false;
            let mut done = false;
            let mut idle = 0usize;
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline && idle < 200 {
                idle = if done { idle + 1 } else { 0 };
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                for request in server.dispatch().requests {
                    if active.is_none() {
                        assert!(request.h2, "expected HTTP/2");
                        assert!(matches!(request.body, BodySource::Empty));
                        let id = request.body_stream.expect("a streamed h2 body id");
                        seen_stream = true;
                        active = Some((id, 0));
                    }
                }
                if let Some((id, bytes)) = active {
                    let pull = server.request_pull(id);
                    let bytes = bytes + pull.chunks.iter().map(Vec::len).sum::<usize>();
                    if pull.done {
                        server.respond(vec![Some(ResponseDescriptor {
                            status: 200,
                            headers: Vec::new(),
                            body: bytes.to_string().into_bytes(),
                            sse: false,
                            sse_cell: None,
                        })]);
                        active = None;
                        done = true;
                    } else {
                        assert!(!pull.cancelled, "h2 upload cancelled");
                        active = Some((id, bytes));
                    }
                }
                reactor.wait(Duration::from_millis(1)).await.expect("wait");
            }
            assert!(done, "h2 upload did not finish");
            assert!(seen_stream, "h2 body was not streamed");
        })
    });

    let port = port_rx.recv().expect("port");
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let request =
            rt_net::FetchRequest::post(format!("http://127.0.0.1:{port}/upload"), body.clone());
        let response = rt_http::fetch_h2c(&reactor, &request, Some(addr))
            .await
            .expect("h2c upload");
        assert_eq!(response.status, 200);
        let reply = response.body_bytes(&reactor);
        assert_eq!(String::from_utf8_lossy(&reply), body.len().to_string());
    });
    handle.join().unwrap();
}

#[test]
fn small_body_stays_buffered_for_body_bytes() {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(64).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server: Server =
                serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            port_tx
                .send(server.local_addr().expect("addr").port())
                .unwrap();

            let mut completions = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                let drained = server.dispatch();
                if drained.requests.is_empty() {
                    reactor.wait(Duration::from_millis(1)).await.expect("wait");
                    continue;
                }
                let request = &drained.requests[0];
                assert!(request.body_stream.is_none(), "small body was streamed");
                assert!(
                    !matches!(request.body, BodySource::Empty),
                    "body was dropped"
                );
                server.respond(vec![Some(ResponseDescriptor {
                    status: 200,
                    headers: Vec::new(),
                    body: b"buffered".to_vec(),
                    sse: false,
                    sse_cell: None,
                })]);
                return;
            }
            panic!("small body was never staged");
        })
    });

    let port = port_rx.recv().expect("port");
    let mut stream = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    stream
        .write_all(b"POST /small HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello")
        .expect("write");
    let mut out = Vec::new();
    stream.read_to_end(&mut out).expect("read");
    assert!(out.ends_with(b"buffered"));
    handle.join().unwrap();
}

#[test]
fn aborting_an_upload_cancels_the_request_stream() {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(64).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server: Server =
                serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            port_tx
                .send(server.local_addr().expect("addr").port())
                .unwrap();

            let mut completions = Vec::new();
            let mut id = None;
            let mut cancelled = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline && !cancelled {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                for request in server.dispatch().requests {
                    id.get_or_insert_with(|| request.body_stream.expect("streamed id"));
                }
                if let Some(stream) = id {
                    let pull = server.request_pull(stream);
                    if pull.cancelled {
                        cancelled = true;
                    } else if pull.done {
                        panic!("an unterminated chunked body ended cleanly");
                    }
                }
                if id.is_some() && server.connection_count() == 0 {
                    let pull = server.request_pull(id.expect("id"));
                    cancelled = pull.cancelled;
                }
                reactor.wait(Duration::from_millis(1)).await.expect("wait");
            }
            assert!(cancelled, "aborted upload did not cancel its stream");
        })
    });

    let port = port_rx.recv().expect("port");
    let mut stream = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).expect("connect");
    stream
        .write_all(b"POST /abort HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
        .expect("head");
    stream.flush().expect("flush head");
    std::thread::sleep(Duration::from_millis(20));
    stream.write_all(b"10\r\nhello").expect("partial chunk");
    stream.flush().expect("flush partial");
    std::thread::sleep(Duration::from_millis(20));
    drop(stream);
    handle.join().unwrap();
}

#[test]
fn closing_the_server_mid_stream_does_not_hang_the_client() {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server: Server =
                serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            port_tx
                .send(server.local_addr().expect("addr").port())
                .unwrap();

            let mut completions = Vec::new();
            let mut started = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                if !started {
                    let drained = server.dispatch();
                    if !drained.requests.is_empty() {
                        let id = server.stream_open(0);
                        server.respond(vec![Some(ResponseDescriptor::streaming(
                            200,
                            Vec::new(),
                            id,
                        ))]);
                        let _ = server.stream_write(0, id, b"partial", false);
                        started = true;
                    }
                }
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
                if started && server.connection_count() > 0 {
                    break;
                }
            }
            drop(server);
        })
    });

    let port = port_rx.recv().expect("port");
    let mut stream = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    stream
        .write_all(b"GET /stream HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .expect("write");
    let mut out = Vec::new();
    let result = stream.read_to_end(&mut out);
    assert!(result.is_ok(), "client hung after server close: {result:?}");
    handle.join().unwrap();
}
