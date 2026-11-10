use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::{serve, ServeConfig};

use super::{
    count_occurrences, echo_body_handler, hello_handler, ok_handler, pong_handler, read_response,
    run, temp_path, try_read_response, unix_handler,
};

/// Drive `conns` concurrent keep-alive clients against a server and assert
/// every one completes every round trip with zero errors. This is the
/// regression guard for the provided-buffer fan-out: with fewer buffers than
/// connections, the kernel terminates multishot `Recv` with `-ENOBUFS`, and the
/// server must re-arm rather than mistake that for EOF and close.
fn run_keepalive_stress(conns: usize, trips: usize) {
    run(async {
        let reactor = Arc::new(Reactor::new(4096).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            ok_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("local addr");

        let errors = Arc::new(AtomicU64::new(0));
        let finished = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..conns {
            let errors = Arc::clone(&errors);
            let finished = Arc::clone(&finished);
            handles.push(std::thread::spawn(move || {
                let mut sock = match TcpStream::connect(addr) {
                    Ok(s) => s,
                    Err(_) => {
                        errors.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                };
                sock.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let req = b"GET / HTTP/1.1\r\nHost: x\r\nConnection: keep-alive\r\n\r\n";
                for _ in 0..trips {
                    if sock.write_all(req).is_err() || try_read_response(&mut sock).is_err() {
                        errors.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                }
                finished.fetch_add(1, Ordering::SeqCst);
            }));
        }

        let deadline = Instant::now() + Duration::from_secs(30);
        while finished.load(Ordering::SeqCst) < conns && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            reactor.wait(Duration::from_millis(2)).await.expect("wait");
        }
        for handle in handles {
            let _ = handle.join();
        }
        assert_eq!(
            finished.load(Ordering::SeqCst),
            conns,
            "every connection completed all round trips"
        );
        assert_eq!(errors.load(Ordering::SeqCst), 0, "no connection errors");
    });
}

#[test]
fn many_concurrent_keepalive_connections() {
    run_keepalive_stress(64, 8);
}

#[test]
fn high_fanout_keepalive_connections() {
    run_keepalive_stress(512, 4);
}

#[test]
fn server_round_trips_a_request_over_loopback() {
    run(async {
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            hello_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("local addr");

        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).expect("connect");
            s.write_all(b"GET /world HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .expect("write");
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).expect("read to end");
            flag.store(true, Ordering::SeqCst);
            buf
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            reactor.wait(Duration::from_millis(20)).await.expect("wait");
        }
        let buf = client.join().expect("client join");
        let text = String::from_utf8_lossy(&buf);
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        assert!(text.ends_with("hello /world"), "{text}");
    });
}

#[test]
fn one_accept_and_one_recv_drain_produce_one_batch() {
    run(async {
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            ok_handler,
        )
        .expect("serve");
        let cell = server.connection_count_cell();
        let addr = server.local_addr().expect("local addr");

        let release = Arc::new(AtomicBool::new(false));
        let clients: Vec<std::thread::JoinHandle<Vec<u8>>> = (0..2)
            .map(|i| {
                let done = Arc::new(AtomicBool::new(false));
                let flag = Arc::clone(&done);
                let release = Arc::clone(&release);
                std::thread::spawn(move || {
                    let mut s = TcpStream::connect(addr).expect("connect");
                    let req = format!("GET /c{i} HTTP/1.1\r\nHost: x\r\n\r\n");
                    s.write_all(req.as_bytes()).expect("write");
                    let buf = read_response(&mut s);
                    flag.store(true, Ordering::SeqCst);
                    while !release.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    buf
                })
            })
            .collect();
        // Track completion via a side channel: spin until both clients responded.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut total_accepted = 0usize;
        let mut total_requests = 0usize;
        let mut count_updates_per_tick = Vec::new();
        while total_requests < 2 && Instant::now() < deadline {
            let report = server.tick(&mut signals).expect("tick");
            total_accepted += report.accepted;
            total_requests += report.requests;
            let n = report.batch.iter().filter(|u| u.cell == cell).count();
            assert!(
                n <= 1,
                "one tick must publish the count cell at most once (got {n})"
            );
            count_updates_per_tick.push(n);
            if total_requests < 2 {
                reactor.wait(Duration::from_millis(20)).await.expect("wait");
            }
        }

        assert_eq!(total_accepted, 2, "one multishot accept produced two conns");
        assert_eq!(server.connection_count(), 2, "both conns live");
        assert_eq!(
            signals.get::<u32>(cell).copied(),
            Some(2),
            "count is a signal"
        );
        assert!(
            count_updates_per_tick.contains(&1),
            "the count cell was published at least once"
        );

        release.store(true, Ordering::SeqCst);
        for handle in clients {
            let buf = handle.join().expect("join");
            assert!(String::from_utf8_lossy(&buf).contains("content-length: 2"));
        }
    });
}

#[test]
fn pipelined_requests_are_handled_in_one_tick() {
    run(async {
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            pong_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("local addr");

        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).expect("connect");
            let mut batch = Vec::new();
            batch.extend_from_slice(b"GET /1 HTTP/1.1\r\nHost: x\r\n\r\n");
            batch.extend_from_slice(b"GET /2 HTTP/1.1\r\nHost: x\r\n\r\n");
            batch.extend_from_slice(b"GET /3 HTTP/1.1\r\nHost: x\r\n\r\n");
            s.write_all(&batch).expect("write");
            let mut buf = Vec::new();
            let mut tmp = [0u8; 512];
            while count_occurrences(&buf, b"HTTP/1.1 200 OK") < 3 {
                match s.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    Err(_) => break,
                }
            }
            flag.store(true, Ordering::SeqCst);
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut total_requests = 0usize;
        let mut max_single_tick = 0usize;
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            let report = server.tick(&mut signals).expect("tick");
            total_requests += report.requests;
            max_single_tick = max_single_tick.max(report.requests);
            if !done.load(Ordering::SeqCst) && total_requests < 3 {
                reactor.wait(Duration::from_millis(20)).await.expect("wait");
            }
        }
        drop(server);
        let _ = client.join();
        assert_eq!(total_requests, 3, "all three requests handled");
        assert_eq!(
            max_single_tick, 3,
            "one recv drain produced one tick handling every pipelined request"
        );
    });
}

#[test]
fn chunked_request_body_reaches_the_handler_intact() {
    run(async {
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            echo_body_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("local addr");

        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let client = std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).expect("connect");
            let head = b"POST /echo HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n6\r\nhel";
            s.write_all(head).expect("write head");
            s.flush().expect("flush");
            std::thread::sleep(Duration::from_millis(30));
            let rest = b"lo-\r\n6\r\n\x00\xffdone\r\n0\r\nX-Trailer: yes\r\n\r\n";
            s.write_all(rest).expect("write rest");
            let response = read_response(&mut s);
            flag.store(true, Ordering::SeqCst);
            response
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            reactor.wait(Duration::from_millis(20)).await.expect("wait");
        }
        let response = client.join().expect("client join");
        assert!(
            response.ends_with(b"hello-\x00\xffdone"),
            "handler did not receive the decoded bytes: {:?}",
            String::from_utf8_lossy(&response)
        );
    });
}

#[test]
fn unix_socket_round_trip() {
    run(async {
        let reactor = Arc::new(Reactor::new(256).expect("reactor"));
        let mut signals = Signals::new();
        let path = temp_path("unix.sock");
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::unix(&path),
            &mut signals,
            unix_handler,
        )
        .expect("serve");
        assert!(server.unix_path().is_some());

        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let client_path = path.clone();
        let client = std::thread::spawn(move || {
            let mut s = UnixStream::connect(&client_path).expect("connect unix");
            s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .expect("write");
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).expect("read");
            flag.store(true, Ordering::SeqCst);
            buf
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            reactor.wait(Duration::from_millis(20)).await.expect("wait");
        }
        let buf = client.join().expect("join");
        assert!(String::from_utf8_lossy(&buf).ends_with("unix-ok"));
        drop(server);
        let _ = std::fs::remove_file(&path);
    });
}
