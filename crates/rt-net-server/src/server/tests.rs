use std::future::Future;
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{Completion, Reactor};
use rt_signals::Signals;

use rt_net_common::http::{Request, Response};

use super::{serve, InflightTx, ServeConfig, TickReport};

fn run<F: Future>(future: F) -> F::Output {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime");
    rt.block_on(future)
}

fn ok_handler(_request: &Request<'_>) -> Response {
    Response::new(204)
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
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            ok_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("addr");
        let client = TcpStream::connect(addr).expect("connect");
        client.set_nonblocking(true).expect("nonblocking");

        let deadline = Instant::now() + Duration::from_secs(3);
        while server.conns.is_empty() && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            if server.conns.is_empty() {
                reactor.wait(Duration::from_millis(1)).await.expect("wait");
            }
        }
        assert!(!server.conns.is_empty(), "the server did not accept");
        drop(client);

        let deadline = Instant::now() + Duration::from_secs(3);
        while (!server.conns.is_empty() || !server.closing.is_empty()) && Instant::now() < deadline
        {
            server.tick(&mut signals).expect("tick");
            reactor.wait(Duration::from_millis(1)).await.expect("wait");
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
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            ok_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("addr");
        let client = TcpStream::connect(addr).expect("connect");
        client.set_nonblocking(true).expect("nonblocking");

        let deadline = Instant::now() + Duration::from_secs(3);
        while server.conns.is_empty() && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            if server.conns.is_empty() {
                reactor.wait(Duration::from_millis(1)).await.expect("wait");
            }
        }
        let cid = *server.conns.keys().next().expect("adopted connection");
        let recv_op = server.conns[&cid].recv_op;
        let slot = server.tx.alloc().expect("transmit slot");
        let send_op = 7_777;
        server.conns.get_mut(&cid).expect("conn").inflight = Some(InflightTx {
            op: send_op,
            slot,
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
    });
}

#[test]
fn connect_close_cycles_leave_no_close_wait() {
    run(async {
        let reactor = Arc::new(Reactor::new(512).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            ok_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("addr");
        let test_deadline = Instant::now() + Duration::from_secs(120);

        for _ in 0..1_000 {
            let client = TcpStream::connect(addr).expect("connect");
            client.set_nonblocking(true).expect("nonblocking");

            let deadline = Instant::now() + Duration::from_secs(2);
            let mut accepted = false;
            while !accepted && Instant::now() < deadline && Instant::now() < test_deadline {
                let report = server.tick(&mut signals).expect("tick");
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
                server.tick(&mut signals).expect("tick");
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
