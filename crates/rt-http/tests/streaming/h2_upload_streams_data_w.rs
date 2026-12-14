use super::*;

#[test]
pub(crate) fn h2_upload_streams_data_with_flow_control() {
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
pub(crate) fn small_body_stays_buffered_for_body_bytes() {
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
pub(crate) fn aborting_an_upload_cancels_the_request_stream() {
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
pub(crate) fn closing_the_server_mid_stream_does_not_hang_the_client() {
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
