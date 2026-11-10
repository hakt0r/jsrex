//! Cleartext HTTP/2 (h2c) over loopback: a prior-knowledge h2c client and an
//! HTTP/1.1 request share one plaintext `serve()` listener.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::client;
use crate::server::{self, BodySource, ResponseDescriptor, ServeConfig};
use crate::StagedRequest;

use super::run;

/// Drive a cleartext server until it has answered `want` requests and drained.
fn serve_plaintext(
    want: usize,
) -> (
    u16,
    mpsc::Receiver<Vec<StagedRequest>>,
    std::thread::JoinHandle<()>,
) {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let (req_tx, req_rx) = mpsc::channel::<Vec<StagedRequest>>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            let port = server.local_addr().expect("local addr").port();
            port_tx.send(port).unwrap();

            let mut completions = Vec::new();
            let mut handled = 0usize;
            let mut collected: Vec<StagedRequest> = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut settle: Option<Instant> = None;
            while Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                let drained = server.dispatch();
                if !drained.requests.is_empty() {
                    let descriptors: Vec<ResponseDescriptor> = drained
                        .requests
                        .iter()
                        .map(|r| ResponseDescriptor {
                            status: 200,
                            headers: vec![("content-type".to_string(), "text/plain".to_string())],
                            body: format!("hello {}", r.url).into_bytes(),
                            sse: false,
                            sse_cell: None,
                        })
                        .collect();
                    collected.extend(drained.requests.into_iter());
                    handled += descriptors.len();
                    if handled >= want {
                        settle = Some(Instant::now() + Duration::from_millis(150));
                    }
                    server.respond(descriptors.into_iter().map(Some).collect());
                }
                if settle.is_some_and(|at| Instant::now() >= at) {
                    break;
                }
                reactor.wait(Duration::from_millis(5)).await.expect("wait");
            }
            let _ = req_tx.send(collected);
        })
    });
    (port_rx.recv().expect("port"), req_rx, handle)
}

/// A prior-knowledge h2c request through our own client on a second reactor.
fn fetch_h2c(url: String, addr: SocketAddr) -> Result<(u16, Vec<u8>), String> {
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let request = rt_net::FetchRequest::get(url);
        let response = client::fetch_h2c(&reactor, &request, Some(addr))
            .await
            .map_err(|e| e.to_string())?;
        let body = response.body_bytes(&reactor);
        Ok((response.status, body))
    })
}

/// A blocking HTTP/1.1 `GET` over a plain socket (the non-preface traffic path).
fn h1_get(addr: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).expect("h1 connect");
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .expect("h1 write");
    let mut out = Vec::new();
    stream.read_to_end(&mut out).expect("h1 read");
    String::from_utf8_lossy(&out).into_owned()
}

/// The HTTP/2 connection preface on a cleartext listener rides the `h2` driver,
/// while a non-preface request on the *same* listener stays HTTP/1.1.
#[test]
fn h2c_and_http1_share_one_cleartext_listener() {
    let (port, req_rx, handle) = serve_plaintext(2);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));

    let (status, body) = fetch_h2c(format!("http://127.0.0.1:{port}/h2"), addr).expect("h2c fetch");
    assert_eq!(status, 200, "h2c status");
    assert_eq!(
        body,
        b"hello /h2",
        "h2c body: {:?}",
        String::from_utf8_lossy(&body)
    );

    let h1 = h1_get(addr, "/h1");
    assert!(h1.starts_with("HTTP/1.1 200"), "h1 response: {h1}");
    assert!(h1.contains("hello /h1"), "h1 body: {h1}");

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 2, "both requests staged");
    let h2 = staged.iter().find(|r| r.h2).expect("an HTTP/2 request");
    assert_eq!(h2.url, "/h2");
    let h1 = staged.iter().find(|r| !r.h2).expect("an HTTP/1.1 request");
    assert_eq!(h1.url, "/h1");
    handle.join().unwrap();
}

/// h2c has no stream, so it must be selected explicitly: an `http` URL without
/// the option and without an HTTPS config is rejected by the h2c client.
#[test]
fn h2c_client_rejects_non_http_scheme() {
    let err = run(async move {
        let reactor = Arc::new(Reactor::new(64).expect("client reactor"));
        let request = rt_net::FetchRequest::get("https://127.0.0.1:1/");
        client::fetch_h2c(&reactor, &request, None)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .expect_err("https must be rejected");
    assert!(err.contains("not http"), "error: {err}");
}

/// The staged h2c POST body is a `BodySource::Ref` whose bytes alias the
/// plaintext arena — no copy (ADR-0002). Reads the ref out of the live arena to
/// prove the payload sits at the named offset.
#[test]
fn h2c_post_body_is_a_zero_copy_arena_ref() {
    let (port_tx, port_rx) = mpsc::channel::<u16>();
    let client = std::thread::spawn(move || {
        let port = port_rx.recv().expect("port");
        run(async move {
            let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
            let addr = SocketAddr::from(([127, 0, 0, 1], port));
            let request = rt_net::FetchRequest::post(
                format!("http://127.0.0.1:{port}/post"),
                b"h2-ref-body".to_vec(),
            );
            client::fetch_h2c(&reactor, &request, Some(addr))
                .await
                .map(|_| ())
        })
        .map_err(|e| e.to_string())
    });

    run(async move {
        let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
        let mut signals = Signals::new();
        let config = ServeConfig::on_port(0).plaintext();
        let mut server = server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
        port_tx
            .send(server.local_addr().expect("addr").port())
            .unwrap();

        let mut completions = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut checked = false;
        while !checked && Instant::now() < deadline {
            completions.clear();
            reactor.drain(&mut completions);
            server.tick(&mut signals, &completions).expect("tick");
            let drained = server.dispatch();
            if !drained.requests.is_empty() {
                let req = &drained.requests[0];
                assert!(req.h2, "served over HTTP/2");
                match &req.body {
                    BodySource::Ref(r) => {
                        let arena = reactor.arena(r.arena);
                        let bytes = &arena[r.offset as usize..(r.offset + r.len) as usize];
                        assert_eq!(bytes, b"h2-ref-body", "body aliases the arena slot");
                    }
                    other => panic!("expected a zero-copy arena ref, got {other:?}"),
                }
                let descriptors: Vec<ResponseDescriptor> = drained
                    .requests
                    .iter()
                    .map(|_| ResponseDescriptor {
                        status: 200,
                        headers: Vec::new(),
                        body: b"ok".to_vec(),
                        sse: false,
                        sse_cell: None,
                    })
                    .collect();
                server.respond(descriptors.into_iter().map(Some).collect());
                checked = true;
            }
            reactor.wait(Duration::from_millis(5)).await.expect("wait");
        }
        assert!(checked, "the h2c POST was not staged in time");
    });

    let _ = client.join();
}
