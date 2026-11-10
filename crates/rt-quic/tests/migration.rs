//! Connection migration: a relay changes the source port mid-request; the
//! server routes the datagram by QUIC connection id and follows the new path.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_quic::{
    serve, Client, ClientOptions, FetchRequest, FetchResponse, ResponseDescriptor, ServeConfig,
    Server,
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
        target: "https://localhost/migrate".to_string(),
        headers: Vec::new(),
        body: b"where".to_vec(),
    }
}

fn echo(req: &rt_quic::StagedRequest) -> ResponseDescriptor {
    ResponseDescriptor {
        id: req.id,
        status: 200,
        headers: Vec::new(),
        body: b"moved".to_vec().into(),
    }
}

fn relay_socket() -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("relay bind");
    socket.set_nonblocking(true).expect("relay nonblocking");
    socket
}

fn pump(
    inbound: &UdpSocket,
    migrated: &UdpSocket,
    active: &UdpSocket,
    client: SocketAddr,
    server: SocketAddr,
) {
    let mut buf = [0u8; 65_536];
    loop {
        let Ok((len, from)) = inbound.recv_from(&mut buf) else {
            break;
        };
        if from == server {
            let _ = inbound.send_to(&buf[..len], client);
        } else {
            let _ = active.send_to(&buf[..len], server);
        }
    }
    loop {
        let Ok((len, _)) = migrated.recv_from(&mut buf) else {
            break;
        };
        let _ = inbound.send_to(&buf[..len], client);
    }
}

async fn drive(
    reactor: &Arc<Reactor>,
    signals: &mut Signals,
    server: &mut Server,
    client: &mut Client,
    inbound: &UdpSocket,
    migrated: &UdpSocket,
) -> FetchResponse {
    let client_addr = client.local_addr();
    let server_addr = server.local_addr();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut completions = Vec::new();
    let mut switched = false;
    loop {
        assert!(Instant::now() < deadline, "timed out after migration");
        completions.clear();
        reactor.drain(&mut completions);
        server.tick(signals, &completions).expect("server tick");
        let requests = server.dispatch();
        if !switched && !requests.is_empty() {
            switched = true;
            client.ping();
        }
        for req in requests {
            server.respond(vec![echo(&req)]);
        }
        client.tick(&completions).expect("client tick");
        let active = if switched { migrated } else { inbound };
        pump(inbound, migrated, active, client_addr, server_addr);
        if let Some(result) = client.take_result() {
            return result.expect("client result");
        }
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    }
}

#[tokio::test]
async fn source_port_change_continues_the_connection() {
    let reactor = Arc::new(Reactor::new(256).expect("reactor"));
    let (cert_pem, key_pem) = self_signed();
    let mut signals = Signals::new();
    let bind = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let config =
        ServeConfig::on_addr(bind).tls(cert_pem.clone().into_bytes(), key_pem.into_bytes());
    let mut server = serve(Arc::clone(&reactor), config, &mut signals).expect("serve");

    let inbound = relay_socket();
    let migrated = relay_socket();
    let inbound_addr = inbound.local_addr().expect("inbound addr");
    let migrated_addr = migrated.local_addr().expect("migrated addr");
    assert_ne!(inbound_addr.port(), migrated_addr.port());

    let options = ClientOptions {
        ca_pem: Some(cert_pem.into_bytes()),
        ..ClientOptions::default()
    };
    let mut client = Client::connect(
        Arc::clone(&reactor),
        inbound_addr,
        "localhost",
        request(),
        options,
    )
    .expect("connect");

    let response = drive(
        &reactor,
        &mut signals,
        &mut server,
        &mut client,
        &inbound,
        &migrated,
    )
    .await;
    assert_eq!(response.status, 200);
    assert_eq!(&response.body[..], b"moved");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut completions = Vec::new();
    while !server.connection_remotes().contains(&migrated_addr) {
        assert!(
            Instant::now() < deadline,
            "the server never followed the new source port"
        );
        completions.clear();
        reactor.drain(&mut completions);
        server
            .tick(&mut signals, &completions)
            .expect("server tick");
        pump(
            &inbound,
            &migrated,
            &migrated,
            client.local_addr(),
            server.local_addr(),
        );
        reactor.wait(Duration::from_millis(2)).await.expect("wait");
    }
    assert_eq!(
        server.connection_count(),
        1,
        "migration must keep one connection"
    );
}
