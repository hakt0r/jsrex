//! WebSocket-over-TLS tests: a `wss://` client against an HTTPS server that
//! upgrades, and the HTTPS upgrade echoing frames over the same tick model.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rt_net::{Incoming, WsMessage};
use rt_ring::Reactor;
use rt_signals::Signals;

use crate::server::{self, ResponseDescriptor, ServeConfig};
use crate::ws_connect;

use super::{request_meta, run, test_identity, trust_roots};

/// Drive an HTTPS server that upgrades every WebSocket request and echoes each
/// inbound data message, until `stop` is set.
fn upgrade_echo_server(
    cert: String,
    key: String,
    stop: Arc<AtomicBool>,
) -> (SocketAddr, JoinHandle<()>) {
    let (addr_tx, addr_rx) = mpsc::channel::<SocketAddr>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).tls(cert.into_bytes(), key.into_bytes());
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            addr_tx.send(server.local_addr().expect("addr")).unwrap();

            let mut completions = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !stop.load(Ordering::SeqCst) && Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                for req in server.dispatch().requests {
                    let headers = request_meta(&reactor, &req).headers;
                    match header(&headers, "sec-websocket-key") {
                        Some(key) => {
                            let extensions = header(&headers, "sec-websocket-extensions");
                            let deflate = rt_net::server_select(extensions.as_deref());
                            server.ws_upgrade(req.conn, &key, deflate).expect("upgrade")
                        }
                        None => server.respond(vec![Some(ResponseDescriptor {
                            status: 200,
                            headers: Vec::new(),
                            body: b"ok".to_vec(),
                            sse: false,
                            sse_cell: None,
                        })]),
                    }
                }
                for (conn, event) in server.take_ws_events() {
                    if let Incoming::Message(msg) = event {
                        let kind = if msg.is_text() { "text" } else { "binary" };
                        server.ws_send(conn, kind, msg.as_bytes()).expect("echo");
                    }
                }
                reactor.wait(Duration::from_millis(5)).await.expect("wait");
            }
        })
    });
    (addr_rx.recv().expect("addr"), handle)
}

/// A `wss://` client against the HTTPS upgrade: the TLS handshake presents the
/// URL host as SNI, the RFC 6455 accept is validated, and a text frame echoes.
#[test]
fn wss_client_handshakes_and_echoes_text() {
    let (cert, key) = test_identity();
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = upgrade_echo_server(cert.clone(), key, Arc::clone(&stop));
    let received = run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let url = format!("wss://localhost:{}/echo", addr.port());
        let config = crate::client_config_from_root_store_http1(trust_roots(&[&cert]));
        let mut ws = ws_connect(&reactor, config, &url, None, None)
            .await
            .expect("wss connect");
        ws.send_text("hello").await.expect("send");
        let event = ws.recv().await.expect("recv");
        ws.close(Some(1000), "bye").await.expect("close");
        event
    });
    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
    assert_eq!(received, Incoming::Message(WsMessage::Text("hello".into())));
}

/// Binary echo rides the same upgrade, and a client ping is auto-answered with a
/// pong by the server under the per-tick frame drain.
#[test]
fn https_upgrade_echoes_binary_and_answers_ping() {
    let (cert, key) = test_identity();
    let stop = Arc::new(AtomicBool::new(false));
    let (addr, handle) = upgrade_echo_server(cert.clone(), key, Arc::clone(&stop));
    let events = run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        let url = format!("wss://localhost:{}/", addr.port());
        let config = crate::client_config_from_root_store_http1(trust_roots(&[&cert]));
        let mut ws = ws_connect(&reactor, config, &url, None, None)
            .await
            .expect("wss connect");
        ws.send_binary(&[1, 2, 3]).await.expect("send binary");
        let echoed = ws.recv().await.expect("recv binary");
        ws.send_ping(b"hi").await.expect("send ping");
        let pong = ws.recv().await.expect("recv pong");
        ws.close(Some(1000), "").await.expect("close");
        (echoed, pong)
    });
    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
    assert_eq!(
        events.0,
        Incoming::Message(WsMessage::Binary(vec![1, 2, 3]))
    );
    assert_eq!(events.1, Incoming::Pong(b"hi".to_vec()));
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}
