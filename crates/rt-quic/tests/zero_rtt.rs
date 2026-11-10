//! 0-RTT: a resuming client sends early data, the server accepts it, and a
//! server that cannot accept it falls back to a normal handshake.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_quic::{
    serve, Client, ClientOptions, ClientSession, FetchRequest, FetchResponse, ResponseDescriptor,
    ServeConfig, Server,
};
use rt_ring::Reactor;
use rt_signals::Signals;

fn self_signed() -> (String, String) {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("rcgen");
    (cert.cert.pem(), cert.signing_key.serialize_pem())
}

fn request() -> FetchRequest {
    FetchRequest {
        method: "GET".to_string(),
        target: "https://localhost/zero-rtt".to_string(),
        headers: Vec::new(),
        body: b"early".to_vec(),
    }
}

fn echo(req: &rt_quic::StagedRequest) -> ResponseDescriptor {
    ResponseDescriptor {
        id: req.id,
        status: 200,
        headers: Vec::new(),
        body: b"resumed".to_vec().into(),
    }
}

fn bound_server(
    reactor: &Arc<Reactor>,
    signals: &mut Signals,
    cert_pem: &str,
    key_pem: &str,
    zero_rtt: bool,
) -> Server {
    let bind = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let config = ServeConfig::on_addr(bind)
        .tls(cert_pem.as_bytes().to_vec(), key_pem.as_bytes().to_vec())
        .zero_rtt(zero_rtt);
    serve(Arc::clone(reactor), config, signals).expect("serve")
}

fn options(cert_pem: &str) -> ClientOptions {
    ClientOptions {
        ca_pem: Some(cert_pem.as_bytes().to_vec()),
        ..ClientOptions::default()
    }
}

async fn drive(
    reactor: &Arc<Reactor>,
    signals: &mut Signals,
    server: &mut Server,
    client: &mut Client,
) -> FetchResponse {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    loop {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for a response"
        );
        completions.clear();
        reactor.drain(&mut completions);
        server.tick(signals, &completions).expect("server tick");
        for req in server.dispatch() {
            server.respond(vec![echo(&req)]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            return result.expect("client result");
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    }
}

#[tokio::test]
async fn resumption_attempts_and_accepts_zero_rtt() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let mut server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, true);
    let addr = server.local_addr();
    let session = Arc::new(
        ClientSession::new(Some(cert_pem.as_bytes().to_vec()), false, true).expect("session"),
    );

    let mut warmup = Client::connect_with_session(
        Arc::clone(&reactor),
        addr,
        "localhost",
        request(),
        options(&cert_pem),
        Arc::clone(&session),
    )
    .expect("warmup connect");
    assert_eq!(
        drive(&reactor, &mut signals, &mut server, &mut warmup)
            .await
            .status,
        200
    );
    drop(warmup);

    let mut resumed = Client::connect_with_session(
        Arc::clone(&reactor),
        addr,
        "localhost",
        request(),
        options(&cert_pem),
        session,
    )
    .expect("resumed connect");
    assert!(
        resumed.zero_rtt_attempted(),
        "a cached ticket must enable 0-RTT"
    );

    let response = drive(&reactor, &mut signals, &mut server, &mut resumed).await;
    assert_eq!(response.status, 200);
    assert_eq!(&response.body[..], b"resumed");
    assert!(
        resumed.zero_rtt_accepted(),
        "the server must accept early data"
    );
}

#[tokio::test]
async fn unavailable_zero_rtt_is_rejected_and_retried() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let mut warmup_server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, true);
    let warmup_addr = warmup_server.local_addr();
    let session = Arc::new(
        ClientSession::new(Some(cert_pem.as_bytes().to_vec()), false, true).expect("session"),
    );

    let mut warmup = Client::connect_with_session(
        Arc::clone(&reactor),
        warmup_addr,
        "localhost",
        request(),
        options(&cert_pem),
        Arc::clone(&session),
    )
    .expect("warmup connect");
    assert_eq!(
        drive(&reactor, &mut signals, &mut warmup_server, &mut warmup)
            .await
            .status,
        200
    );
    drop(warmup);

    let mut strict_server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, false);
    let strict_addr = strict_server.local_addr();
    let mut rejected = Client::connect_with_session(
        Arc::clone(&reactor),
        strict_addr,
        "localhost",
        request(),
        options(&cert_pem),
        session,
    )
    .expect("rejected connect");
    assert!(
        rejected.zero_rtt_attempted(),
        "the client still offers early data"
    );

    let response = drive(&reactor, &mut signals, &mut strict_server, &mut rejected).await;
    assert_eq!(
        response.status, 200,
        "the request must be retried after rejection"
    );
    assert!(
        !rejected.zero_rtt_accepted(),
        "the strict server must not accept early data"
    );
}
