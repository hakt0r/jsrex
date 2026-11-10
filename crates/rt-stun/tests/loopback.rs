use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rt_net::UdpSocket;
use rt_ring::{Op, Reactor};
use rt_stun::server::{Auth, Credential, ServerConfig, UdpBindingServer};
use rt_stun::turn::{TurnConfig, TurnServer, TurnServerConfig};
use rt_stun::{ClientOptions, Error};

/// A loopback exchange settles in milliseconds; this bounds a wedged run
/// (stolen or unparsed datagram) without ever racing a loaded machine.
const EXCHANGE: Duration = Duration::from_secs(60);

/// Run `future`, failing with the operation's name instead of hanging forever.
async fn within<F: Future>(what: &str, future: F) -> F::Output {
    match tokio::time::timeout(EXCHANGE, future).await {
        Ok(value) => value,
        Err(_) => panic!("{what} did not settle within {EXCHANGE:?}"),
    }
}

fn loopback(port: u16) -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)
}

fn reactor() -> Arc<Reactor> {
    Arc::new(Reactor::new(512).expect("reactor"))
}

fn payload(reactor: &Reactor, datagram: &rt_net::Datagram) -> Vec<u8> {
    let start = datagram.buf.offset as usize;
    let end = start + datagram.buf.len as usize;
    reactor.arena(datagram.buf.arena)[start..end].to_vec()
}

fn stop(reactor: &Reactor, cancel: &rt_net::CancelToken) {
    if let Some(op) = cancel.cancel() {
        let _ = reactor.submit(Op::Cancel { target: op });
    }
}

#[tokio::test]
async fn binding_round_trip_on_loopback() {
    let reactor = reactor();
    let mut server = UdpBindingServer::bind(reactor.clone(), loopback(0), ServerConfig::default())
        .expect("bind");
    let addr = server.local_addr();
    let task = tokio::spawn(async move {
        let _ = within("binding server next", server.next()).await;
    });
    let binding = within(
        "binding request",
        rt_stun::bind(reactor, addr, ClientOptions::default()),
    )
    .await
    .expect("bind");
    assert_eq!(binding.mapped.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    assert_eq!(binding.response_origin, Some(addr));
    within("binding server task", task).await.expect("server task");
}

#[tokio::test]
async fn binding_with_short_term_credentials() {
    let reactor = reactor();
    let config = ServerConfig {
        auth: Auth::ShortTerm(vec![Credential {
            username: "alice".to_string(),
            password: "wonderland".to_string(),
        }]),
        ..ServerConfig::default()
    };
    let mut server = UdpBindingServer::bind(reactor.clone(), loopback(0), config).expect("bind");
    let addr = server.local_addr();
    let task = tokio::spawn(async move {
        let _ = within("binding server next", server.next()).await;
    });
    let options = ClientOptions {
        username: Some("alice".to_string()),
        password: Some("wonderland".to_string()),
        ..ClientOptions::default()
    };
    let binding = within("binding request", rt_stun::bind(reactor, addr, options))
        .await
        .expect("binding");
    assert_eq!(binding.mapped.port() != 0, true);
    within("binding server task", task).await.expect("server task");
}

#[tokio::test]
async fn binding_with_long_term_credentials() {
    let reactor = reactor();
    let config = ServerConfig {
        auth: Auth::LongTerm {
            realm: "jsrex.example".to_string(),
            users: vec![Credential {
                username: "bob".to_string(),
                password: "builder".to_string(),
            }],
        },
        ..ServerConfig::default()
    };
    let mut server = UdpBindingServer::bind(reactor.clone(), loopback(0), config).expect("bind");
    let addr = server.local_addr();
    let task = tokio::spawn(async move {
        for _ in 0..2 {
            let _ = within("binding server next", server.next()).await;
        }
    });
    let options = ClientOptions {
        username: Some("bob".to_string()),
        password: Some("builder".to_string()),
        ..ClientOptions::default()
    };
    let binding = within("binding request", rt_stun::bind(reactor, addr, options))
        .await
        .expect("binding");
    assert_eq!(binding.mapped.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
    within("binding server task", task).await.expect("server task");
}

#[tokio::test]
async fn bad_long_term_password_is_rejected() {
    let reactor = reactor();
    let config = ServerConfig {
        auth: Auth::LongTerm {
            realm: "jsrex.example".to_string(),
            users: vec![Credential {
                username: "bob".to_string(),
                password: "builder".to_string(),
            }],
        },
        ..ServerConfig::default()
    };
    let mut server = UdpBindingServer::bind(reactor.clone(), loopback(0), config).expect("bind");
    let addr = server.local_addr();
    let task = tokio::spawn(async move {
        for _ in 0..2 {
            let _ = within("binding server next", server.next()).await;
        }
    });
    let options = ClientOptions {
        username: Some("bob".to_string()),
        password: Some("wrong".to_string()),
        ..ClientOptions::default()
    };
    let result = within("binding request", rt_stun::bind(reactor, addr, options)).await;
    assert!(matches!(result, Err(Error::Response(401, _))));
    within("binding server task", task).await.expect("server task");
}

fn turn_config() -> TurnServerConfig {
    TurnServerConfig {
        realm: "jsrex.example".to_string(),
        users: vec![Credential {
            username: "alice".to_string(),
            password: "s3cret".to_string(),
        }],
        software: Some("jsrex test".to_string()),
        relay_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        lifetime: Duration::from_secs(600),
        fingerprint: true,
    }
}

#[tokio::test]
async fn turn_relays_channel_data_both_ways() {
    let reactor = reactor();
    let mut server =
        TurnServer::bind(reactor.clone(), loopback(0), turn_config()).expect("turn server");
    let server_addr = server.local_addr();
    let cancel = server.cancel_token();
    let task = tokio::spawn(async move {
        let _ = server.run().await;
    });

    let mut allocation = within(
        "allocate",
        rt_stun::turn::allocate(
            reactor.clone(),
            TurnConfig::new(server_addr, "alice", "s3cret"),
        ),
    )
    .await
    .expect("allocate");
    assert_eq!(allocation.relayed.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));

    let mut peer = UdpSocket::bind(reactor.clone(), loopback(0), false).expect("peer");
    let peer_addr = peer.local_addr();
    let channel = within("channel bind", allocation.channel_bind(peer_addr))
        .await
        .expect("channel bind");
    assert!((0x4000..=0x7fff).contains(&channel));

    within("allocation send", allocation.send_to(peer_addr, b"ping"))
        .await
        .expect("send");
    let datagram = within("peer recv", peer.recv_from())
        .await
        .expect("peer recv");
    assert_eq!(payload(&reactor, &datagram), b"ping");
    assert_eq!(datagram.from, allocation.relayed);
    reactor.release(datagram.buf);

    within(
        "peer send",
        peer.send_to(b"pong", allocation.relayed),
    )
    .await
    .expect("peer send");
    let (from, data) = within("allocation recv", allocation.recv_from())
        .await
        .expect("allocation recv");
    assert_eq!(from, peer_addr);
    assert_eq!(data, b"pong");

    stop(&reactor, &cancel);
    within("turn server shutdown", task)
        .await
        .expect("server task");
}

#[tokio::test]
async fn turn_rejects_bad_credentials() {
    let reactor = reactor();
    let mut server =
        TurnServer::bind(reactor.clone(), loopback(0), turn_config()).expect("turn server");
    let server_addr = server.local_addr();
    let cancel = server.cancel_token();
    let task = tokio::spawn(async move {
        let _ = server.run().await;
    });

    let result = within(
        "allocate with bad credentials",
        rt_stun::turn::allocate(
            reactor.clone(),
            TurnConfig::new(server_addr, "alice", "wrong"),
        ),
    )
    .await;
    assert!(matches!(result, Err(Error::Response(401, _))));

    stop(&reactor, &cancel);
    within("turn server shutdown", task)
        .await
        .expect("server task");
}

#[tokio::test]
async fn turn_refresh_zero_deallocates() {
    let reactor = reactor();
    let mut server =
        TurnServer::bind(reactor.clone(), loopback(0), turn_config()).expect("turn server");
    let server_addr = server.local_addr();
    let cancel = server.cancel_token();
    let task = tokio::spawn(async move {
        let _ = server.run().await;
    });

    let mut allocation = within(
        "allocate",
        rt_stun::turn::allocate(
            reactor.clone(),
            TurnConfig::new(server_addr, "alice", "s3cret"),
        ),
    )
    .await
    .expect("allocate");
    within("refresh zero", allocation.refresh(Duration::ZERO))
        .await
        .expect("refresh zero");
    let peer = UdpSocket::bind(reactor.clone(), loopback(0), false).expect("peer");
    let result = within(
        "create permission after deallocation",
        allocation.create_permission(peer.local_addr()),
    )
    .await;
    assert!(matches!(result, Err(Error::Response(437, _))));

    stop(&reactor, &cancel);
    within("turn server shutdown", task)
        .await
        .expect("server task");
}
