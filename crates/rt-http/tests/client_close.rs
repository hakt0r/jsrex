//! A peer that closes before the TLS handshake finishes must fail the fetch
//! immediately. It used to sit out the whole request timeout, and the client's
//! `handshake` loop span without awaiting when the close arrived.

use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_http::fetch_with;
use rt_net::FetchRequest;
use rt_ring::Reactor;

#[test]
fn a_peer_that_closes_during_the_handshake_fails_fast() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind closer");
    let addr = listener.local_addr().expect("closer addr");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
        }
    });

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("tokio runtime");
    runtime.block_on(async move {
        let reactor = Arc::new(Reactor::new(256).expect("client reactor"));
        let mut request = FetchRequest::get(format!("https://127.0.0.1:{}/", addr.port()));
        request.timeout = Duration::from_secs(5);

        let started = Instant::now();
        let error = fetch_with(&reactor, &request)
            .await
            .expect_err("a peer that closes during the handshake cannot serve a request");

        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the close must reject the fetch instead of timing it out: {error}"
        );
    });
}
