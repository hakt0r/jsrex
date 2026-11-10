//! Track D WebSocket tests: handshake, frame I/O, fragmentation, masking, close.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::http::{Request, Response};
use crate::ws::{
    accept_key, encode_frame, parse_frame_with, Frame, Incoming, WsClient, WsMessage, OP_BINARY,
    OP_CLOSE, OP_CONTINUATION, OP_PING, OP_PONG, OP_TEXT,
};
use crate::{serve, ServeConfig};

use super::run;

fn ws_handler(_req: &Request<'_>) -> Response {
    Response::websocket()
}

/// The RFC 6455 §1.3 example: this key must yield this accept value.
#[test]
fn handshake_accept_key_matches_rfc6455() {
    assert_eq!(
        accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

/// Bind an upgrading server, hand its address to `body` on another thread, and
/// tick while echoing every message until `done` is set.
pub(super) fn run_ws_server<F>(body: F)
where
    F: FnOnce(std::net::SocketAddr, Arc<AtomicBool>) + Send + 'static,
{
    run(async {
        let reactor = Arc::new(Reactor::new(1024).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            ws_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("local addr");

        let done = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&done);
        let client = std::thread::spawn(move || body(addr, signal));

        let deadline = Instant::now() + Duration::from_secs(10);
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            for (cid, event) in server.take_ws_events() {
                if let Incoming::Message(msg) = event {
                    server.ws_send(cid, &msg).expect("echo");
                }
            }
            reactor.wait(Duration::from_millis(2)).await.expect("wait");
        }
        client.join().expect("client thread");
    });
}

pub(super) fn client_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("client runtime")
}

/// Read one unmasked server frame from `stream`, accumulating into `buf`.
pub(super) fn read_server_frame(stream: &mut TcpStream, buf: &mut Vec<u8>) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut chunk = [0u8; 4096];
    loop {
        if let Some((frame, used)) = parse_frame_with(buf, false, true).expect("parse server frame")
        {
            buf.drain(..used);
            return frame;
        }
        assert!(
            Instant::now() < deadline,
            "timed out reading a server frame"
        );
        let n = stream.read(&mut chunk).expect("read");
        assert!(n > 0, "server closed before sending a frame");
        buf.extend_from_slice(&chunk[..n]);
    }
}

pub(super) fn read_upgrade_response(stream: &mut TcpStream) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        assert!(Instant::now() < deadline, "timed out reading the handshake");
        let n = stream.read(&mut chunk).expect("read handshake");
        assert!(n > 0, "server closed during the handshake");
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn client_handshake(stream: &mut TcpStream, key: &str) {
    client_handshake_with(stream, key, None);
}

pub(super) fn client_handshake_with(stream: &mut TcpStream, key: &str, extensions: Option<&str>) {
    let extensions = extensions
        .map(|value| format!("Sec-WebSocket-Extensions: {value}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n{extensions}\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .expect("write handshake");
}

pub(super) fn close_handshake(stream: &mut TcpStream, buf: &mut Vec<u8>) {
    stream
        .write_all(&encode_frame(
            OP_CLOSE,
            true,
            &1000u16.to_be_bytes(),
            Some([5, 5, 5, 5]),
        ))
        .expect("close");
    let _ = read_server_frame(stream, buf);
}

/// A raw-client round trip: the handshake, a fragmented message the server must
/// reassemble, a ping the server must pong, and a close the server must echo.
#[test]
fn server_upgrades_and_speaks_frames() {
    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        client_handshake(&mut stream, key);

        let text = read_upgrade_response(&mut stream);
        assert!(text.starts_with("HTTP/1.1 101 "), "{text}");
        let expected = format!("sec-websocket-accept: {}", accept_key(key));
        assert!(
            text.to_ascii_lowercase()
                .contains(&expected.to_ascii_lowercase()),
            "{text}"
        );

        // A fragmented text message: a TEXT frame then a CONTINUATION frame.
        let mask = [0x11, 0x22, 0x33, 0x44];
        stream
            .write_all(&encode_frame(OP_TEXT, false, b"Hello, ", Some(mask)))
            .expect("frame 1");
        stream
            .write_all(&encode_frame(OP_CONTINUATION, true, b"world!", Some(mask)))
            .expect("frame 2");
        let mut buf = Vec::new();
        let frame = read_server_frame(&mut stream, &mut buf);
        assert!(frame.fin, "echoed message is a single frame");
        assert_eq!(frame.opcode, OP_TEXT);
        assert_eq!(frame.payload, b"Hello, world!");

        // A ping is answered by an unmasked pong with the same payload.
        stream
            .write_all(&encode_frame(OP_PING, true, b"beep", Some(mask)))
            .expect("ping");
        let pong = read_server_frame(&mut stream, &mut buf);
        assert_eq!(pong.opcode, OP_PONG);
        assert_eq!(pong.payload, b"beep");

        // A close is echoed.
        stream
            .write_all(&encode_frame(
                OP_CLOSE,
                true,
                &1000u16.to_be_bytes(),
                Some(mask),
            ))
            .expect("close");
        let echo = read_server_frame(&mut stream, &mut buf);
        assert_eq!(echo.opcode, OP_CLOSE);

        done.store(true, Ordering::SeqCst);
    });
}

/// A message larger than one transmit slot is fragmented into continuation
/// frames and reassembled intact by the client.
#[test]
fn server_fragments_a_large_outbound_message() {
    run(async {
        let reactor = Arc::new(Reactor::new(1024).expect("reactor"));
        let mut signals = Signals::new();
        let mut server = serve(
            Arc::clone(&reactor),
            ServeConfig::on_port(0),
            &mut signals,
            ws_handler,
        )
        .expect("serve");
        let addr = server.local_addr().expect("local addr");

        let payload = vec![b'Z'; 100_000];
        let expected = payload.clone();
        let done = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&done);
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(addr).expect("connect");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            client_handshake(&mut stream, "CCCCCCCCCCCCCCCCCCCCCC==");
            let _ = read_upgrade_response(&mut stream);
            stream
                .write_all(&encode_frame(OP_TEXT, true, b"go", Some([2, 2, 2, 2])))
                .expect("trigger");

            let mut buf = Vec::new();
            let mut message = Vec::new();
            let mut first = true;
            loop {
                let frame = read_server_frame(&mut stream, &mut buf);
                if first {
                    assert_eq!(frame.opcode, OP_BINARY, "first fragment carries the opcode");
                    assert!(!frame.fin, "a large message is fragmented");
                    first = false;
                } else {
                    assert_eq!(frame.opcode, OP_CONTINUATION);
                }
                message.extend_from_slice(&frame.payload);
                if frame.fin {
                    break;
                }
            }
            assert_eq!(message, expected);
            signal.store(true, Ordering::SeqCst);
        });

        let deadline = Instant::now() + Duration::from_secs(10);
        while !done.load(Ordering::SeqCst) && Instant::now() < deadline {
            server.tick(&mut signals).expect("tick");
            for (cid, event) in server.take_ws_events() {
                if let Incoming::Message(_) = event {
                    server.ws_send_binary(cid, &payload).expect("send binary");
                }
            }
            reactor.wait(Duration::from_millis(2)).await.expect("wait");
        }
        client.join().expect("client thread");
    });
}

/// A client frame that is not masked is a protocol error: the server replies with
/// close code 1002 rather than accepting it.
#[test]
fn unmasked_client_frame_is_rejected() {
    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        client_handshake(&mut stream, "AAAAAAAAAAAAAAAAAAAAAA==");
        let _ = read_upgrade_response(&mut stream);

        stream
            .write_all(&encode_frame(OP_TEXT, true, b"nope", None))
            .expect("unmasked frame");
        let mut buf = Vec::new();
        let frame = read_server_frame(&mut stream, &mut buf);
        assert_eq!(frame.opcode, OP_CLOSE);
        assert_eq!(frame.payload, 1002u16.to_be_bytes());
        done.store(true, Ordering::SeqCst);
    });
}

/// The `WsClient` end to end against the plain server: text, binary, ping/pong,
/// and close.
#[test]
fn client_round_trips_text_binary_ping_and_close() {
    run_ws_server(|addr, done| {
        client_runtime().block_on(async move {
            let reactor = Arc::new(Reactor::new(1024).expect("client reactor"));
            let url = format!("ws://127.0.0.1:{}/", addr.port());
            let mut client = WsClient::connect(&reactor, &url).await.expect("connect");

            client.send_text("hello").await.expect("send text");
            assert_eq!(
                client.recv().await.expect("recv text"),
                Incoming::Message(WsMessage::Text("hello".into()))
            );

            client
                .send_binary(&[1, 2, 3, 4])
                .await
                .expect("send binary");
            assert_eq!(
                client.recv().await.expect("recv binary"),
                Incoming::Message(WsMessage::Binary(vec![1, 2, 3, 4]))
            );

            client.send_ping(b"marco").await.expect("send ping");
            assert_eq!(
                client.recv().await.expect("recv pong"),
                Incoming::Pong(b"marco".to_vec())
            );

            client.close(Some(1000), "done").await.expect("close");
            done.store(true, Ordering::SeqCst);
        });
    });
}

/// A large message the server must reassemble from continuation frames across
/// several masked frames (one per fixup) arrives intact.
#[test]
fn large_fragmented_message_round_trips() {
    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        client_handshake(&mut stream, "BBBBBBBBBBBBBBBBBBBBBB==");
        let _ = read_upgrade_response(&mut stream);

        let payload = vec![b'x'; 1000];
        let mask = [9, 8, 7, 6];
        stream
            .write_all(&encode_frame(OP_TEXT, false, &payload[..500], Some(mask)))
            .expect("fragment 1");
        stream
            .write_all(&encode_frame(
                OP_CONTINUATION,
                false,
                &payload[500..750],
                Some(mask),
            ))
            .expect("fragment 2");
        stream
            .write_all(&encode_frame(
                OP_CONTINUATION,
                true,
                &payload[750..],
                Some(mask),
            ))
            .expect("fragment 3");

        let mut buf = Vec::new();
        let frame = read_server_frame(&mut stream, &mut buf);
        assert_eq!(frame.opcode, OP_TEXT);
        assert_eq!(frame.payload, payload);

        stream
            .write_all(&encode_frame(
                OP_CLOSE,
                true,
                &1000u16.to_be_bytes(),
                Some([1, 1, 1, 1]),
            ))
            .expect("close");
        done.store(true, Ordering::SeqCst);
    });
}

/// A client whose receive is dropped mid-flight leaves one op armed; shutdown
/// cancels and reaps it before the descriptor goes away.
#[test]
fn shutdown_settles_an_armed_receive() {
    run_ws_server(|addr, done| {
        client_runtime().block_on(async move {
            let reactor = Arc::new(Reactor::new(1024).expect("client reactor"));
            let url = format!("ws://127.0.0.1:{}/", addr.port());
            let mut client = WsClient::connect(&reactor, &url).await.expect("connect");
            let baseline = reactor.in_flight();

            {
                let mut armed = Box::pin(client.recv());
                let _ = tokio::time::timeout(Duration::from_millis(50), &mut armed).await;
            }
            assert!(
                reactor.in_flight() > baseline,
                "the receive is armed on the ring"
            );

            client.shutdown().await;
            assert_eq!(
                reactor.in_flight(),
                baseline,
                "shutdown settles the armed receive"
            );
            assert_eq!(
                reactor.ready_refs(),
                0,
                "shutdown releases unclaimed frames"
            );
            done.store(true, Ordering::SeqCst);
        });
    });
}
