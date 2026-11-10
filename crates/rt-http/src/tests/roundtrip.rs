use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use rt_ring::Reactor;

use crate::client;
use crate::server::BodySource;

use super::{alpn_client_config, run, serve_thread, test_identity, SERVE_BUDGET};

static NEXT_UPLOAD: AtomicU32 = AtomicU32::new(10_000);

/// A tiny in-process HTTPS/1.1 client: our `fetch` on a second reactor, on
/// another thread, over real loopback TCP. The config advertises only
/// `http/1.1`, so the round trip exercises the preserved HTTP/1.1 path.
fn client_fetch(url: String, ca_pem: String) -> Result<(u16, Vec<u8>), String> {
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let config = alpn_client_config(&[&ca_pem], &[b"http/1.1"]);
        let request = rt_net::FetchRequest::get(url);
        let response = client::fetch_with_config(&reactor, &request, config)
            .await
            .map_err(|e| e.to_string())?;
        let body = response.body_bytes(&reactor);
        Ok((response.status, body))
    })
}

#[test]
fn https_round_trips_through_the_ring() {
    let (cert_pem, key_pem) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert_pem.clone(), key_pem, 1);

    let (status, body) =
        client_fetch(format!("https://localhost:{port}/hello"), cert_pem).expect("client fetch");
    assert_eq!(status, 200, "status");
    assert_eq!(
        body,
        b"hello /hello",
        "body: {:?}",
        String::from_utf8_lossy(&body)
    );

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 1, "one request staged");
    assert_eq!(staged[0].meta.method, "GET");
    assert_eq!(staged[0].meta.target, "/hello");
    assert!(
        !staged[0].request.h2,
        "an http/1.1 offer must use the HTTP/1.1 path"
    );
    handle.join().unwrap();
}

/// Per-request plaintext + transmit arenas must come back: sustained fetches
/// keep the client reactor's arena count flat.
#[test]
fn repeated_fetches_do_not_grow_the_arena_count() {
    let (cert_pem, key_pem) = test_identity();
    let (port, _req_rx, handle) = serve_thread(cert_pem.clone(), key_pem, 16);

    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let url = format!("https://localhost:{port}/hello");
        let mut baseline = None;
        for i in 0..16 {
            let config = alpn_client_config(&[&cert_pem], &[b"http/1.1"]);
            let request = rt_net::FetchRequest::get(url.clone());
            let response = client::fetch_with_config(&reactor, &request, config)
                .await
                .expect("fetch");
            assert_eq!(response.status, 200);
            response.release(&reactor);
            // The plaintext arena is held until its released ref is reclaimed.
            reactor.drain(&mut Vec::new());
            let count = reactor.arena_count();
            let base = *baseline.get_or_insert(count);
            assert_eq!(count, base, "arena count grew on fetch {i}");
        }
    });

    handle.join().unwrap();
}

#[test]
fn decrypted_request_body_is_an_arena_ref() {
    let (cert_pem, key_pem) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert_pem.clone(), key_pem, 1);

    // POST a small body; over HTTP/1.1 the plaintext must arrive as a zero-copy
    // arena ref.
    let body = b"payload-body".to_vec();
    let url = format!("https://localhost:{port}/post");
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let config = alpn_client_config(&[&cert_pem], &[b"http/1.1"]);
        let request = rt_net::FetchRequest::post(url, body);
        let response = client::fetch_with_config(&reactor, &request, config)
            .await
            .expect("fetch");
        assert_eq!(response.status, 200);
    });

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 1);
    let req = &staged[0].request;
    assert_eq!(staged[0].meta.method, "POST");
    match &req.body {
        BodySource::Ref(r) => {
            assert_eq!(r.len as usize, b"payload-body".len(), "arena ref length");
        }
        other => panic!("expected a zero-copy arena body ref, got {other:?}"),
    }
    handle.join().unwrap();
}

/// A body past `H1_BODY_THRESHOLD` must not be sent on a single h2 stream: a
/// peer that advertises no `INITIAL_WINDOW_SIZE` caps it at 64 KiB per RTT.
#[test]
fn a_large_buffered_body_falls_back_to_http1() {
    let (cert_pem, key_pem) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert_pem.clone(), key_pem, 1);
    let body = vec![b'x'; 8 * 1024 * 1024];
    let expected = body.len();
    let url = format!("https://localhost:{port}/big");

    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let config = alpn_client_config(&[&cert_pem], &[b"h2", b"http/1.1"]);
        let mut request = rt_net::FetchRequest::post(url, body);
        request.timeout = SERVE_BUDGET;
        let response = client::fetch_with_config(&reactor, &request, config)
            .await
            .expect("fetch");
        assert_eq!(response.status, 200);
        response.release(&reactor);
    });

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 1);
    assert!(
        !staged[0].request.h2,
        "a large body must fall back to HTTP/1.1 instead of the h2 stream window"
    );
    match &staged[0].request.body {
        BodySource::Owned(bytes) => assert_eq!(bytes.len(), expected, "whole body arrived"),
        other => panic!("expected the streamed body, got {other:?}"),
    }
    handle.join().unwrap();
}

/// A producer-supplied body stream is chunked over HTTP/1.1 and honours the
/// upload queue's backpressure end to end.
#[test]
fn a_live_body_stream_is_chunked_over_http1() {
    let (cert_pem, key_pem) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert_pem.clone(), key_pem, 1);
    let url = format!("https://localhost:{port}/upload");
    let id = NEXT_UPLOAD.fetch_add(1, Ordering::Relaxed);

    let expected = run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let config = alpn_client_config(&[&cert_pem], &[b"h2", b"http/1.1"]);
        let chunks: Vec<Vec<u8>> = (0..8u8).map(|i| vec![b'a' + i; 32 * 1024]).collect();
        let whole: Vec<u8> = chunks.iter().flatten().copied().collect();

        crate::register_upload(id);
        let mut request = rt_net::FetchRequest::post(url, Vec::new());
        request.body_stream = Some(id);

        let pump = tokio::spawn(async move {
            for chunk in chunks {
                crate::push_upload(id, chunk, false)
                    .await
                    .expect("push chunk");
            }
            crate::push_upload(id, Vec::new(), true)
                .await
                .expect("end body");
        });

        let started =
            crate::start_fetch_stream(&reactor, &request, config, None, Some("localhost"))
                .await
                .expect("streamed upload");
        pump.await.expect("pump");
        assert_eq!(started.status, 200);
        rt_net::cancel_stream(started.id);
        whole
    });

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 1);
    assert!(!staged[0].request.h2, "a live body stream uses HTTP/1.1");
    match &staged[0].request.body {
        BodySource::Owned(bytes) => assert_eq!(bytes, &expected, "every chunk arrived in order"),
        other => panic!("expected the streamed body, got {other:?}"),
    }
    handle.join().unwrap();
}

/// A TLS request head must survive the rest of its own burst. Podman sends a
/// chunked upload head and its body in separate records; the read slot is reused
/// for the body and the next request, so a staged head cannot alias it.
#[test]
fn tls_chunked_head_survives_the_body_and_next_request() {
    let (cert_pem, key_pem) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert_pem.clone(), key_pem, 2);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));

    let client =
        crate::client_config_with_ca_pem_http1(cert_pem.as_bytes()).expect("client config");
    let server_name = rustls::pki_types::ServerName::try_from("localhost").expect("name");
    let tls = rustls::ClientConnection::new(client, server_name).expect("tls client");
    let mut stream = rustls::StreamOwned::new(tls, TcpStream::connect(addr).expect("connect"));
    let payload = vec![b'x'; 64 * 1024];
    let mut raw = Vec::new();
    raw.extend_from_slice(
        b"POST /one HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\
          Connection: keep-alive\r\n\r\n",
    );
    raw.extend_from_slice(format!("{:x}\r\n", payload.len()).as_bytes());
    raw.extend_from_slice(&payload);
    raw.extend_from_slice(
        b"\r\n0\r\n\r\nGET /two HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
    );
    stream.write_all(&raw).expect("write");
    let mut reply = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => reply.extend_from_slice(&buf[..n]),
            Err(ref e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("read: {e}"),
        }
    }

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 2, "two requests staged");
    assert_eq!(staged[0].meta.method, "POST", "the chunked head is intact");
    assert_eq!(
        staged[0].meta.target, "/one",
        "the chunked target is intact"
    );
    assert_eq!(staged[1].meta.method, "GET", "the pipelined head is intact");
    assert_eq!(
        staged[1].meta.target, "/two",
        "the pipelined target is intact"
    );
    match &staged[0].request.body {
        BodySource::Owned(bytes) => assert_eq!(bytes.len(), payload.len(), "chunked body"),
        other => panic!("expected owned chunked body, got {other:?}"),
    }
    handle.join().unwrap();
}
