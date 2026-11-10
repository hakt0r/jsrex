    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    use rt_ring::{Completion, Op};

    use super::*;

    fn run<F: std::future::Future>(f: F) -> F::Output {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .expect("build tokio runtime");
        rt.block_on(f)
    }

    fn plaintext_server(reactor: &Arc<Reactor>, signals: &mut Signals) -> Server {
        serve(
            Arc::clone(reactor),
            ServeConfig::on_port(0).plaintext(),
            signals,
        )
        .expect("serve")
    }

    /// Retire the real accept op so a synthetic terminal completion cannot
    /// leave a second multishot accept armed on the same listener.
    async fn retire_accept(
        server: &mut Server,
        reactor: &Arc<Reactor>,
        signals: &mut Signals,
    ) -> OpId {
        let real = server.accept_op.take().expect("accept op");
        reactor.submit(Op::Cancel { target: real }).expect("cancel");
        let mut sink = Vec::new();
        for _ in 0..10 {
            sink.clear();
            reactor.drain(&mut sink);
            server.tick(signals, &sink).expect("tick");
            let _ = server.dispatch();
            if sink.is_empty() {
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
            }
        }
        real
    }

    #[test]
    fn transient_accept_error_rearms_the_listener() {
        run(async {
            let reactor = Arc::new(Reactor::new(128).expect("reactor"));
            let mut signals = Signals::new();
            let mut server = plaintext_server(&reactor, &mut signals);
            let addr = server.local_addr().expect("addr");
            let real = retire_accept(&mut server, &reactor, &mut signals).await;

            server.accept_op = Some(real);
            let aborted = Completion {
                op: real,
                result: -libc::ECONNABORTED,
                flags: 0,
            };
            server.tick(&mut signals, &[aborted]).expect("tick");
            assert!(
                server.accepting,
                "a transient accept error must not stop accepting"
            );
            let rearmed = server.accept_op.expect("re-armed accept op");
            assert_ne!(rearmed, real, "the accept op must be re-submitted");

            let mut client = TcpStream::connect(addr).expect("connect");
            client.set_nonblocking(true).expect("nonblocking");
            client
                .write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .expect("write");

            let deadline = Instant::now() + Duration::from_secs(3);
            let mut served = false;
            let mut got = Vec::new();
            let mut comps = Vec::new();
            let mut buf = [0u8; 1024];
            while Instant::now() < deadline {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                let drained = server.dispatch();
                if !drained.requests.is_empty() {
                    let responses: Vec<ResponseDescriptor> = drained
                        .requests
                        .iter()
                        .map(|_| ResponseDescriptor {
                            status: 200,
                            headers: vec![("content-length".to_string(), "2".to_string())],
                            body: b"ok".to_vec(),
                            sse: false,
                            sse_cell: None,
                        })
                        .collect();
                    server.respond(responses.into_iter().map(Some).collect());
                    served = true;
                }
                match client.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => got.extend_from_slice(&buf[..n]),
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => panic!("read response: {e}"),
                }
                if served && got.windows(2).any(|w| w == b"ok") {
                    break;
                }
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
            }
            assert!(
                served,
                "the listener did not accept after a transient accept error"
            );
            assert!(
                got.windows(2).any(|w| w == b"ok"),
                "response body: {:?}",
                String::from_utf8_lossy(&got)
            );
        });
    }

    fn deferred() -> ResponseDescriptor {
        ResponseDescriptor {
            status: 0,
            headers: Vec::new(),
            body: Vec::new(),
            sse: false,
            sse_cell: None,
        }
    }

    fn answer(body: &[u8]) -> ResponseDescriptor {
        ResponseDescriptor {
            status: 200,
            headers: vec![("content-length".to_string(), body.len().to_string())],
            body: body.to_vec(),
            sse: false,
            sse_cell: None,
        }
    }

    fn read_available(stream: &mut TcpStream) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buf = [0u8; 256];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        out
    }

    #[test]
    fn a_slow_handler_does_not_block_another_connection() {
        run(async {
            let reactor = Arc::new(Reactor::new(256).expect("reactor"));
            let mut signals = Signals::new();
            let mut server = plaintext_server(&reactor, &mut signals);
            let addr = server.local_addr().expect("addr");
            let mut slow = TcpStream::connect(addr).expect("connect slow");
            let mut fast = TcpStream::connect(addr).expect("connect fast");
            for (client, path) in [(&mut slow, "/a"), (&mut fast, "/b")] {
                client.set_nonblocking(true).expect("nonblocking");
                client
                    .write_all(
                        format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                            .as_bytes(),
                    )
                    .expect("write");
            }

            let mut staged = Vec::new();
            let mut comps = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            while staged.len() < 2 && Instant::now() < deadline {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                staged.extend(server.dispatch().requests);
                if staged.len() < 2 {
                    reactor.wait(Duration::from_millis(2)).await.expect("wait");
                }
            }
            assert_eq!(staged.len(), 2, "both requests should be staged");

            // /a is still running; /b is ready. Emit /b without waiting for /a.
            let descriptors: Vec<Option<ResponseDescriptor>> = staged
                .iter()
                .map(|r| {
                    Some(if r.url.contains("/a") {
                        deferred()
                    } else {
                        answer(b"b")
                    })
                })
                .collect();
            server.respond(descriptors);

            let deadline = Instant::now() + Duration::from_secs(3);
            let mut got = Vec::new();
            while got.is_empty() && Instant::now() < deadline {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                got = read_available(&mut fast);
                if got.is_empty() {
                    reactor.wait(Duration::from_millis(2)).await.expect("wait");
                }
            }
            assert!(
                got.windows(1).any(|w| w == b"b"),
                "fast response: {:?}",
                String::from_utf8_lossy(&got)
            );
            assert!(
                read_available(&mut slow).is_empty(),
                "the slow connection must not be answered early"
            );

            // The deferred /a is now the only pending slot; answer it.
            server.respond(vec![Some(answer(b"a"))]);
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut got = Vec::new();
            while got.is_empty() && Instant::now() < deadline {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                got = read_available(&mut slow);
                if got.is_empty() {
                    reactor.wait(Duration::from_millis(2)).await.expect("wait");
                }
            }
            assert!(
                got.windows(1).any(|w| w == b"a"),
                "slow response: {:?}",
                String::from_utf8_lossy(&got)
            );
        });
    }

    #[test]
    fn fatal_accept_error_stops_accepting() {
        run(async {
            let reactor = Arc::new(Reactor::new(128).expect("reactor"));
            let mut signals = Signals::new();
            let mut server = plaintext_server(&reactor, &mut signals);
            let real = retire_accept(&mut server, &reactor, &mut signals).await;

            server.accept_op = Some(real);
            let fatal = Completion {
                op: real,
                result: -libc::EBADF,
                flags: 0,
            };
            server.tick(&mut signals, &[fatal]).expect("tick");
            assert!(!server.accepting, "a fatal accept error stops accepting");
            assert!(server.accept_op.is_none(), "no accept op is left armed");
        });
    }

    fn close_wait_count(port: u16) -> usize {
        let Ok(table) = std::fs::read_to_string("/proc/self/net/tcp") else {
            return 0;
        };
        let needle = format!(":{port:04X}");
        table
            .lines()
            .skip(1)
            .filter(|line| {
                let mut fields = line.split_whitespace();
                let _slot = fields.next();
                let local = fields.next().unwrap_or_default();
                let _remote = fields.next();
                let state = fields.next().unwrap_or_default();
                local.ends_with(&needle) && state == "08"
            })
            .count()
    }

    #[test]
    fn eof_close_reclaims_the_recv_slot() {
        run(async {
            let reactor = Arc::new(Reactor::new(128).expect("reactor"));
            let mut signals = Signals::new();
            let mut server = plaintext_server(&reactor, &mut signals);
            let addr = server.local_addr().expect("addr");
            let client = TcpStream::connect(addr).expect("connect");
            client.set_nonblocking(true).expect("nonblocking");
            let mut comps = Vec::new();

            let deadline = Instant::now() + Duration::from_secs(3);
            while server.conns.is_empty() && Instant::now() < deadline {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                if server.conns.is_empty() {
                    reactor.wait(Duration::from_millis(1)).await.expect("wait");
                }
            }
            assert!(!server.conns.is_empty(), "the server did not accept");
            drop(client);

            let deadline = Instant::now() + Duration::from_secs(3);
            while (!server.conns.is_empty() || !server.closing.is_empty())
                && Instant::now() < deadline
            {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                if !server.conns.is_empty() || !server.closing.is_empty() {
                    reactor.wait(Duration::from_millis(1)).await.expect("wait");
                }
            }
            assert!(
                server.conns.is_empty(),
                "the EOF connection was not retired"
            );
            assert!(server.closing.is_empty(), "a closing connection lingered");
            assert_eq!(server.connection_count(), 0);
            assert_eq!(reactor.ready_refs(), 0, "an uncollected recv ref leaked");
        });
    }

    #[test]
    fn close_waits_for_an_inflight_send() {
        run(async {
            let reactor = Arc::new(Reactor::new(128).expect("reactor"));
            let mut signals = Signals::new();
            let mut server = plaintext_server(&reactor, &mut signals);
            let addr = server.local_addr().expect("addr");
            let client = TcpStream::connect(addr).expect("connect");
            client.set_nonblocking(true).expect("nonblocking");
            let mut comps = Vec::new();

            let deadline = Instant::now() + Duration::from_secs(3);
            while server.conns.is_empty() && Instant::now() < deadline {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                if server.conns.is_empty() {
                    reactor.wait(Duration::from_millis(1)).await.expect("wait");
                }
            }
            let cid = *server.conns.keys().next().expect("adopted connection");
            let recv_op = server.conns[&cid].recv_op;
            let slot = server.tx.alloc().expect("transmit slot");
            let send_op = 7_777;
            server.conns.get_mut(&cid).expect("conn").inflight = Some(Inflight {
                op: send_op,
                total: 1,
                sent: 0,
            });
            server.send_index.insert(send_op, cid);

            let mut report = TickReport::default();
            server.close_conn(cid, &mut report);
            assert!(!server.conns.contains_key(&cid));
            assert!(
                server.closing.contains_key(&cid),
                "close must wait for the send"
            );
            assert_eq!(
                server.connection_count(),
                1,
                "the slot was freed before the CQE"
            );

            let recv = Completion {
                op: recv_op,
                result: -libc::ECANCELED,
                flags: 0,
            };
            server.settle_closing_recv(cid, &recv, &mut report);
            assert!(
                server.closing.contains_key(&cid),
                "the send is still unsettled"
            );

            server.settle_closing_send(cid, send_op, &mut report);
            assert!(
                server.closing.is_empty(),
                "the settled connection was not retired"
            );
            assert_eq!(server.connection_count(), 0);
            assert_eq!(server.force_retired(), 0);
            drop(client);
            let _ = slot;
        });
    }

    #[test]
    fn handoff_waits_while_a_recv_is_armed() {
        run(async {
            let reactor = Arc::new(Reactor::new(128).expect("reactor"));
            let mut signals = Signals::new();
            let mut server = plaintext_server(&reactor, &mut signals);
            let addr = server.local_addr().expect("addr");
            let client = TcpStream::connect(addr).expect("connect");
            client.set_nonblocking(true).expect("nonblocking");
            let mut comps = Vec::new();

            let deadline = Instant::now() + Duration::from_secs(3);
            while server.conns.is_empty() && Instant::now() < deadline {
                comps.clear();
                reactor.drain(&mut comps);
                server.tick(&mut signals, &comps).expect("tick");
                if server.conns.is_empty() {
                    reactor.wait(Duration::from_millis(1)).await.expect("wait");
                }
            }
            let cid = *server.conns.keys().next().expect("adopted connection");
            let channel = "ws3-handoff-test";

            let moved = server.pass_connection(cid, channel);
            assert!(
                moved.is_ok(),
                "an armed recv is settled before the move: {moved:?}"
            );
            assert!(
                handoff::take(channel).is_some(),
                "the connection was not handed off"
            );
            assert_eq!(server.connection_count(), 0);
            drop(client);
        });
    }

    #[test]
    fn connect_close_cycles_leave_no_close_wait() {
        run(async {
            let reactor = Arc::new(Reactor::new(512).expect("reactor"));
            let mut signals = Signals::new();
            let mut server = plaintext_server(&reactor, &mut signals);
            let addr = server.local_addr().expect("addr");
            let mut comps = Vec::new();
            let test_deadline = Instant::now() + Duration::from_secs(120);

            for _ in 0..1_000 {
                let client = TcpStream::connect(addr).expect("connect");
                client.set_nonblocking(true).expect("nonblocking");

                let deadline = Instant::now() + Duration::from_secs(2);
                let mut accepted = false;
                while !accepted && Instant::now() < deadline && Instant::now() < test_deadline {
                    comps.clear();
                    reactor.drain(&mut comps);
                    let report = server.tick(&mut signals, &comps).expect("tick");
                    accepted = report.accepted > 0 || !server.conns.is_empty();
                    if !accepted {
                        reactor.wait(Duration::from_millis(1)).await.expect("wait");
                    }
                }
                assert!(accepted, "the server did not accept a cycle connection");
                drop(client);

                let deadline = Instant::now() + Duration::from_secs(2);
                while (!server.conns.is_empty() || !server.closing.is_empty())
                    && Instant::now() < deadline
                    && Instant::now() < test_deadline
                {
                    comps.clear();
                    reactor.drain(&mut comps);
                    server.tick(&mut signals, &comps).expect("tick");
                    if !server.conns.is_empty() || !server.closing.is_empty() {
                        reactor.wait(Duration::from_millis(1)).await.expect("wait");
                    }
                }
                assert!(
                    server.conns.is_empty() && server.closing.is_empty(),
                    "a cycle connection was not retired"
                );
            }

            assert_eq!(server.connection_count(), 0);
            assert_eq!(server.force_retired(), 0);
            assert_eq!(
                reactor.ready_refs(),
                0,
                "a recv slot leaked over the cycles"
            );
            assert_eq!(
                close_wait_count(addr.port()),
                0,
                "CLOSE-WAIT sockets remained"
            );
        });
    }
