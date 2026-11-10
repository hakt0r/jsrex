use std::sync::Arc;

use rt_ring::Reactor;

use crate::client;
use crate::server::BodySource;
use crate::tls;
use crate::ClientConfig;

use super::{alpn_client_config, run, serve_thread, test_identity};

/// Fetch `url` with our client over its own reactor, on a second thread.
fn fetch(url: String, config: ClientConfig) -> Result<(u16, Vec<u8>), String> {
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let request = rt_net::FetchRequest::get(url);
        let response = client::fetch_with_config(&reactor, &request, config)
            .await
            .map_err(|e| e.to_string())?;
        let body = response.body_bytes(&reactor);
        Ok((response.status, body))
    })
}

/// The default client advertises `h2`, so a jsrex h2 server negotiates it and
/// `fetch` drives the `h2` machinery — the server stages the request as HTTP/2.
#[test]
fn fetch_uses_http2_when_the_server_negotiates_it() {
    let (cert, key) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert.clone(), key, 1);

    let config = tls::client_config_with_ca_pem(cert.as_bytes()).expect("client config");
    let (status, body) = fetch(format!("https://localhost:{port}/hello"), config).expect("fetch");
    assert_eq!(status, 200);
    assert_eq!(
        body,
        b"hello /hello",
        "body: {:?}",
        String::from_utf8_lossy(&body)
    );

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 1);
    assert!(
        staged[0].request.h2,
        "the request must have been served over HTTP/2"
    );
    assert_eq!(staged[0].meta.target, "/hello");
    handle.join().unwrap();
}

/// An `h2`-only ALPN offer also round-trips: the client selects `h2` from the
/// negotiated protocol, not from the request.
#[test]
fn http2_only_offer_round_trips() {
    let (cert, key) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert.clone(), key, 1);

    let config = alpn_client_config(&[&cert], &[b"h2"]);
    let (status, body) = fetch(format!("https://localhost:{port}/only"), config).expect("fetch");
    assert_eq!(status, 200);
    assert_eq!(
        body,
        b"hello /only",
        "body: {:?}",
        String::from_utf8_lossy(&body)
    );

    let staged = req_rx.recv().expect("staged requests");
    assert!(staged[0].request.h2);
    handle.join().unwrap();
}

/// A POST body over HTTP/2 arrives intact; the h2 server stages it as a
/// zero-copy arena ref, exactly like the HTTP/1.1 plaintext path.
#[test]
fn http2_post_body_round_trips() {
    let (cert, key) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert.clone(), key, 1);

    let url = format!("https://localhost:{port}/post");
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let config = tls::client_config_with_ca_pem(cert.as_bytes()).expect("config");
        let request = rt_net::FetchRequest::post(url, b"h2-payload".to_vec());
        let response = client::fetch_with_config(&reactor, &request, config)
            .await
            .expect("fetch");
        assert_eq!(response.status, 200);
    });

    let staged = req_rx.recv().expect("staged requests");
    assert!(staged[0].request.h2);
    assert_eq!(staged[0].meta.method, "POST");
    match &staged[0].request.body {
        BodySource::Ref(r) => assert_eq!(r.len as usize, b"h2-payload".len()),
        other => panic!("expected the HTTP/2 zero-copy arena ref, got {other:?}"),
    }
    handle.join().unwrap();
}

/// A body larger than one rustls plaintext buffer / transmit slot must span
/// multiple TLS records. The server dispatches the head before the body has
/// finished arriving, so the test server drains the stream before responding.
#[test]
fn http2_large_post_body_spans_tls_slots() {
    let (cert, key) = test_identity();
    let (port, req_rx, handle) = serve_thread(cert.clone(), key, 1);

    let payload: Vec<u8> = (0..200 * 1024).map(|i| (i % 251) as u8).collect();
    let expected = payload.clone();
    let url = format!("https://localhost:{port}/large");
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let config = tls::client_config_with_ca_pem(cert.as_bytes()).expect("config");
        let request = rt_net::FetchRequest::post(url, payload);
        let response = client::fetch_with_config(&reactor, &request, config)
            .await
            .expect("fetch");
        assert_eq!(response.status, 200);
        let body = response.body_bytes(&reactor);
        assert_eq!(
            body,
            b"hello /large",
            "body: {:?}",
            String::from_utf8_lossy(&body)
        );
    });

    let staged = req_rx.recv().expect("staged requests");
    assert_eq!(staged.len(), 1);
    assert!(staged[0].request.h2);
    assert_eq!(staged[0].meta.method, "POST");
    match &staged[0].request.body {
        BodySource::Owned(body) => {
            assert_eq!(body, &expected, "server did not receive the whole body")
        }
        other => panic!("expected the drained stream body, got {other:?}"),
    }
    handle.join().unwrap();
}
