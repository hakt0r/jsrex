//! RFC 7692 `permessage-deflate` negotiation and round-trip tests.

use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use rt_ring::Reactor;

use crate::ws::{
    encode_frame, encode_frame_rsv1, permessage_deflate, Incoming, WsClient, WsMessage, OP_BINARY,
    OP_PING, OP_PONG, OP_TEXT,
};

use super::ws::{
    client_handshake_with, client_runtime, close_handshake, read_server_frame,
    read_upgrade_response, run_ws_server,
};

/// A client that offers `permessage-deflate` gets it accepted with both
/// no-context-takeover parameters; an unusable offer simply declines it.
#[test]
fn permessage_deflate_is_negotiated_and_invalid_offers_are_declined() {
    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        client_handshake_with(
            &mut stream,
            "DDDDDDDDDDDDDDDDDDDDDD==",
            Some("permessage-deflate; client_max_window_bits"),
        );
        let head = read_upgrade_response(&mut stream).to_ascii_lowercase();
        assert!(head.contains("sec-websocket-extensions:"), "{head}");
        assert!(head.contains("permessage-deflate"), "{head}");
        assert!(head.contains("server_no_context_takeover"), "{head}");
        assert!(head.contains("client_no_context_takeover"), "{head}");
        assert!(head.contains("client_max_window_bits=15"), "{head}");
        let mut buf = Vec::new();
        close_handshake(&mut stream, &mut buf);
        done.store(true, Ordering::SeqCst);
    });

    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        client_handshake_with(
            &mut stream,
            "EEEEEEEEEEEEEEEEEEEEEE==",
            Some("permessage-deflate; client_max_window_bits=99"),
        );
        let head = read_upgrade_response(&mut stream).to_ascii_lowercase();
        assert!(!head.contains("sec-websocket-extensions"), "{head}");
        let mut buf = Vec::new();
        close_handshake(&mut stream, &mut buf);
        done.store(true, Ordering::SeqCst);
    });
}

/// A compressed text message decompresses on the server and its echoed reply is
/// compressed back: RSV1 is set on both wire frames.
#[test]
fn compressed_text_round_trips() {
    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        client_handshake_with(
            &mut stream,
            "FFFFFFFFFFFFFFFFFFFFFF==",
            Some("permessage-deflate"),
        );
        let _ = read_upgrade_response(&mut stream);

        let payload = "permessage-deflate ".repeat(64).into_bytes();
        let compressed = permessage_deflate::compress(&payload).expect("compress");
        assert!(compressed.len() < payload.len());
        stream
            .write_all(&encode_frame_rsv1(
                OP_TEXT,
                true,
                &compressed,
                Some([3, 3, 3, 3]),
                true,
            ))
            .expect("compressed text");

        let mut buf = Vec::new();
        let frame = read_server_frame(&mut stream, &mut buf);
        assert!(frame.rsv1, "echoed text is compressed");
        assert_eq!(frame.opcode, OP_TEXT);
        let decoded = permessage_deflate::decompress(&frame.payload, 1 << 20).expect("decompress");
        assert_eq!(decoded, payload);

        close_handshake(&mut stream, &mut buf);
        done.store(true, Ordering::SeqCst);
    });
}

/// Binary frames take the same negotiated path.
#[test]
fn compressed_binary_round_trips() {
    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        client_handshake_with(
            &mut stream,
            "GGGGGGGGGGGGGGGGGGGGGG==",
            Some("permessage-deflate"),
        );
        let _ = read_upgrade_response(&mut stream);

        let payload: Vec<u8> = (0..4096).map(|i| (i % 7) as u8).collect();
        let compressed = permessage_deflate::compress(&payload).expect("compress");
        stream
            .write_all(&encode_frame_rsv1(
                OP_BINARY,
                true,
                &compressed,
                Some([7, 7, 7, 7]),
                true,
            ))
            .expect("compressed binary");

        let mut buf = Vec::new();
        let frame = read_server_frame(&mut stream, &mut buf);
        assert!(frame.rsv1, "echoed binary is compressed");
        assert_eq!(frame.opcode, OP_BINARY);
        let decoded = permessage_deflate::decompress(&frame.payload, 1 << 20).expect("decompress");
        assert_eq!(decoded, payload);

        close_handshake(&mut stream, &mut buf);
        done.store(true, Ordering::SeqCst);
    });
}

/// Control frames stay uncompressed even when the extension is active.
#[test]
fn control_frames_are_never_compressed() {
    run_ws_server(|addr, done| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        client_handshake_with(
            &mut stream,
            "HHHHHHHHHHHHHHHHHHHHHH==",
            Some("permessage-deflate"),
        );
        let _ = read_upgrade_response(&mut stream);

        let mut buf = Vec::new();
        stream
            .write_all(&encode_frame(OP_PING, true, b"beep", Some([4, 4, 4, 4])))
            .expect("ping");
        let pong = read_server_frame(&mut stream, &mut buf);
        assert_eq!(pong.opcode, OP_PONG);
        assert!(!pong.rsv1, "pong must not set RSV1");
        assert_eq!(pong.payload, b"beep");

        close_handshake(&mut stream, &mut buf);
        done.store(true, Ordering::SeqCst);
    });
}

/// The `WsClient` offers the extension, so a large binary message is compressed
/// in both directions and still arrives byte-for-byte intact.
#[test]
fn client_compresses_large_binary_round_trip() {
    run_ws_server(|addr, done| {
        client_runtime().block_on(async move {
            let reactor = Arc::new(Reactor::new(1024).expect("client reactor"));
            let url = format!("ws://127.0.0.1:{}/", addr.port());
            let mut client = WsClient::connect(&reactor, &url).await.expect("connect");
            let payload = vec![b'Q'; 40_000];
            client.send_binary(&payload).await.expect("send binary");
            match client.recv().await.expect("recv binary") {
                Incoming::Message(WsMessage::Binary(bytes)) => assert_eq!(bytes, payload),
                other => panic!("unexpected event: {other:?}"),
            }
            client.close(Some(1000), "done").await.expect("close");
            done.store(true, Ordering::SeqCst);
        });
    });
}
