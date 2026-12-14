use super::*;

    #[test]
    pub(crate) fn close_waits_for_an_inflight_send() {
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
    pub(crate) fn handoff_waits_while_a_recv_is_armed() {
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
    pub(crate) fn connect_close_cycles_leave_no_close_wait() {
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
