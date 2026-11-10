//! End-to-end HTTP/3 over the io_uring reactor.
//!
//! A real `quinn-proto` server and client, driven on `rt-ring`'s UDP ops, run a
//! full QUIC handshake and an HTTP/3 request/response over loopback. Nothing is
//! mocked: the same datagram path a deployed server uses is exercised here.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_quic::{serve, Client, ClientOptions, FetchRequest, ResponseDescriptor, ServeConfig};
use rt_ring::Reactor;
use rt_signals::Signals;

fn self_signed() -> (String, String) {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).expect("rcgen");
    (cert.cert.pem(), cert.signing_key.serialize_pem())
}

fn request() -> FetchRequest {
    FetchRequest {
        method: "GET".to_string(),
        target: "https://localhost/hello".to_string(),
        headers: vec![("x-echo".to_string(), "quic".to_string())],
        body: b"ping".to_vec(),
    }
}

fn echo(req: &rt_quic::StagedRequest) -> ResponseDescriptor {
    ResponseDescriptor {
        id: req.id,
        status: 200,
        headers: vec![("content-type".to_string(), "text/plain".to_string())],
        body: b"hello over http/3".to_vec().into(),
    }
}

fn patterned(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| seed.wrapping_add((i % 251) as u8))
        .collect()
}

fn bound_server(
    reactor: &Arc<Reactor>,
    signals: &mut Signals,
    cert_pem: &str,
    key_pem: &str,
    config: impl FnOnce(ServeConfig) -> ServeConfig,
) -> rt_quic::Server {
    let bind = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let config = config(ServeConfig::on_addr(bind))
        .tls(cert_pem.as_bytes().to_vec(), key_pem.as_bytes().to_vec());
    serve(Arc::clone(reactor), config, signals).expect("serve")
}

#[tokio::test]
async fn http3_request_response_over_loopback() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();

    let mut signals = Signals::new();
    let bind = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let config =
        ServeConfig::on_addr(bind).tls(cert_pem.clone().into_bytes(), key_pem.into_bytes());
    let mut server = serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
    let addr = server.local_addr();

    let options = ClientOptions {
        ca_pem: Some(cert_pem.into_bytes()),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(Arc::clone(&reactor), addr, "localhost", request(), options)
        .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    let response = loop {
        assert!(Instant::now() < deadline, "timed out before a response");
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        for req in server.dispatch() {
            server.respond(vec![echo(&req)]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            break result.expect("client result");
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    };

    assert_eq!(response.status, 200);
    assert_eq!(&response.body[..], b"hello over http/3");
    assert!(response
        .headers
        .iter()
        .any(|(k, v)| k == "content-type" && v == "text/plain"));
}

#[tokio::test]
async fn repeated_response_header_uses_the_dynamic_table() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let mut server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, |config| config);
    let addr = server.local_addr();

    let options = ClientOptions {
        ca_pem: Some(cert_pem.into_bytes()),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(Arc::clone(&reactor), addr, "localhost", request(), options)
        .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    let response = loop {
        assert!(Instant::now() < deadline, "timed out before a response");
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        for req in server.dispatch() {
            server.respond(vec![ResponseDescriptor {
                id: req.id,
                status: 200,
                headers: vec![
                    ("x-dynamic".to_string(), "repeat-me".to_string()),
                    ("x-dynamic".to_string(), "repeat-me".to_string()),
                ],
                body: b"ok".to_vec().into(),
            }]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            break result.expect("client result");
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    };

    assert_eq!(response.status, 200);
    let repeats = response
        .headers
        .iter()
        .filter(|(name, value)| name == "x-dynamic" && value == "repeat-me")
        .count();
    assert_eq!(repeats, 2, "both repeated header values must round-trip");
    assert!(
        client.dynamic_table_blocks() >= 1,
        "the repeated header must be decoded from the dynamic table, got {}",
        client.dynamic_table_blocks()
    );
}

#[tokio::test]
async fn idle_connection_is_reaped() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let mut server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, |config| {
        config.idle_timeout(Duration::from_millis(150))
    });
    let addr = server.local_addr();

    let options = ClientOptions {
        ca_pem: Some(cert_pem.into_bytes()),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(Arc::clone(&reactor), addr, "localhost", request(), options)
        .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut completions = Vec::new();
    while server.connection_count() > 0 {
        assert!(
            Instant::now() < deadline,
            "an idle connection was never reaped"
        );
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        client.tick(&completions).expect("client tick");
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    }
    assert_eq!(server.connection_count(), 0);
}

#[tokio::test]
async fn shutdown_sends_goaway_and_closes() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let mut server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, |config| config);
    let addr = server.local_addr();

    let options = ClientOptions {
        ca_pem: Some(cert_pem.into_bytes()),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(Arc::clone(&reactor), addr, "localhost", request(), options)
        .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    let response = loop {
        assert!(Instant::now() < deadline, "timed out before a response");
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        for req in server.dispatch() {
            server.respond(vec![echo(&req)]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            break result.expect("client result");
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    };
    assert_eq!(response.status, 200);

    server.shutdown();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !server.is_closed() {
        assert!(
            Instant::now() < deadline,
            "graceful shutdown never completed"
        );
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        client.tick(&completions).expect("client tick");
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    }
    assert_eq!(server.connection_count(), 0);
}

#[tokio::test]
async fn configured_stream_limit_is_advertised_and_traffic_still_flows() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let mut server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, |config| {
        config.max_concurrent_streams(3)
    });
    assert_eq!(server.max_concurrent_streams(), 3);

    let addr = server.local_addr();
    let options = ClientOptions {
        ca_pem: Some(cert_pem.into_bytes()),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(Arc::clone(&reactor), addr, "localhost", request(), options)
        .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    let response = loop {
        assert!(Instant::now() < deadline, "a limited server never answered");
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        for req in server.dispatch() {
            server.respond(vec![echo(&req)]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            break result.expect("client result");
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    };
    assert_eq!(response.status, 200);
}

#[tokio::test]
async fn large_body_spans_flow_control_windows() {
    const REQUEST_LEN: usize = 2 * 1024 * 1024;
    const RESPONSE_LEN: usize = 3 * 1024 * 1024;

    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let mut server = bound_server(&reactor, &mut signals, &cert_pem, &key_pem, |config| config);
    let addr = server.local_addr();

    let request_body = patterned(REQUEST_LEN, 7);
    let response_body = patterned(RESPONSE_LEN, 23);
    let mut request = request();
    request.body = request_body.clone();

    let options = ClientOptions {
        ca_pem: Some(cert_pem.into_bytes()),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(Arc::clone(&reactor), addr, "localhost", request, options)
        .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(40);
    let mut completions = Vec::new();
    let response = loop {
        assert!(
            Instant::now() < deadline,
            "timed out transferring large bodies"
        );
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        for req in server.dispatch() {
            assert_eq!(req.body.len(), REQUEST_LEN, "request body was truncated");
            assert_eq!(req.body.first(), Some(&request_body[0]));
            assert_eq!(req.body.last(), request_body.last());
            server.respond(vec![ResponseDescriptor {
                id: req.id,
                status: 200,
                headers: Vec::new(),
                body: response_body.clone().into(),
            }]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            break result.expect("client result");
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    };

    assert_eq!(response.status, 200);
    assert_eq!(
        response.body.len(),
        RESPONSE_LEN,
        "response body was truncated"
    );
    assert_eq!(
        &response.body[..],
        response_body,
        "response body was corrupted"
    );
}

#[tokio::test]
async fn untrusted_certificate_is_rejected() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();

    let mut signals = Signals::new();
    let bind = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let config = ServeConfig::on_addr(bind).tls(cert_pem.into_bytes(), key_pem.into_bytes());
    let mut server = serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
    let addr = server.local_addr();

    let mut client = Client::connect(
        Arc::clone(&reactor),
        addr,
        "localhost",
        request(),
        ClientOptions::default(),
    )
    .expect("connect");

    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    let result = loop {
        assert!(
            Instant::now() < deadline,
            "a self-signed cert must be rejected, not hang"
        );
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        for req in server.dispatch() {
            server.respond(vec![echo(&req)]);
        }
        client.tick(&completions).expect("client tick");
        if let Some(result) = client.take_result() {
            break result;
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    };

    assert!(
        result.is_err(),
        "an untrusted self-signed cert must be rejected"
    );
}

#[tokio::test]
async fn idle_request_overruns_its_deadline() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").expect("silent socket");
    let remote = silent.local_addr().expect("silent addr");

    let options = ClientOptions {
        timeout: Duration::from_millis(50),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(
        Arc::clone(&reactor),
        remote,
        "localhost",
        request(),
        options,
    )
    .expect("connect");

    assert!(!client.timed_out(), "fresh request is within its budget");
    while !client.timed_out() {
        client.tick(&[]).expect("client tick");
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    }
    assert!(
        client.take_result().is_none(),
        "a silent server yields no result"
    );
}
