//! HTTP/2 server edge behaviour over raw h2c: GOAWAY on graceful close, the
//! advertised concurrent-stream limit with `REFUSED_STREAM`, and request
//! trailers preserved on the staged request.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::http2::H2_PREFACE;
use crate::server::{self, ResponseDescriptor, ServeConfig};
use crate::StagedRequest;

use super::run;

const FRAME_HEADERS: u8 = 0x1;
const FRAME_DATA: u8 = 0x0;
const FRAME_SETTINGS: u8 = 0x4;
const FRAME_GOAWAY: u8 = 0x7;
const FRAME_RST_STREAM: u8 = 0x3;
const FLAG_ACK: u8 = 0x1;
const FLAG_END_STREAM: u8 = 0x1;
const FLAG_END_HEADERS: u8 = 0x4;

const SETTINGS_MAX_CONCURRENT_STREAMS: u16 = 0x3;
const REFUSED_STREAM: u32 = 0x7;

/// `POST http://…/` — static-table `:method POST`, `:scheme http`, `:path /`.
const POST_BLOCK: &[u8] = &[0x83, 0x86, 0x84];
/// `GET http://…/`.
const GET_BLOCK: &[u8] = &[0x82, 0x86, 0x84];
/// A literal-without-indexing `x-checksum: abc` trailer.
const TRAILER_BLOCK: &[u8] = &[
    0x00, 10, b'x', b'-', b'c', b'h', b'e', b'c', b'k', b's', b'u', b'm', 3, b'a', b'b', b'c',
];

struct Frame {
    kind: u8,
    flags: u8,
    stream: u32,
    payload: Vec<u8>,
}

fn read_frame(stream: &mut TcpStream) -> Frame {
    let mut head = [0u8; 9];
    stream.read_exact(&mut head).expect("frame header");
    let len = ((head[0] as usize) << 16) | ((head[1] as usize) << 8) | head[2] as usize;
    let stream_id = u32::from_be_bytes([head[5] & 0x7f, head[6], head[7], head[8]]);
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).expect("frame payload");
    Frame {
        kind: head[3],
        flags: head[4],
        stream: stream_id,
        payload,
    }
}

fn write_frame(io: &mut TcpStream, kind: u8, flags: u8, stream_id: u32, payload: &[u8]) {
    let len = payload.len() as u32;
    let mut head = [0u8; 9];
    head[0] = (len >> 16) as u8;
    head[1] = (len >> 8) as u8;
    head[2] = len as u8;
    head[3] = kind;
    head[4] = flags;
    head[5..].copy_from_slice(&(stream_id & 0x7fff_ffff).to_be_bytes());
    io.write_all(&head).expect("frame header");
    io.write_all(payload).expect("frame payload");
}

fn connect(addr: SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(addr).expect("h2c connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    stream.write_all(H2_PREFACE).expect("preface");
    write_frame(&mut stream, FRAME_SETTINGS, 0, 0, &[]);
    stream.flush().expect("flush");
    stream
}

/// Read the server's initial SETTINGS and return its advertised
/// `MAX_CONCURRENT_STREAMS` (0 when absent).
fn read_max_concurrent(stream: &mut TcpStream) -> u32 {
    loop {
        let frame = read_frame(stream);
        if frame.kind != FRAME_SETTINGS || frame.flags & FLAG_ACK != 0 {
            continue;
        }
        for entry in frame.payload.chunks_exact(6) {
            let id = (u16::from(entry[0]) << 8) | u16::from(entry[1]);
            if id == SETTINGS_MAX_CONCURRENT_STREAMS {
                return u32::from_be_bytes([entry[2], entry[3], entry[4], entry[5]]);
            }
        }
        return 0;
    }
}

fn read_until_data_end(stream: &mut TcpStream, id: u32) -> Vec<u8> {
    loop {
        let frame = read_frame(stream);
        if frame.stream == id && frame.kind == FRAME_DATA && frame.flags & FLAG_END_STREAM != 0 {
            return frame.payload;
        }
    }
}

/// A cleartext h2c server driven on its own thread. `stop` triggers a graceful
/// [`server::Server::shutdown`]; the collected staged requests come back on the
/// receiver once the server drains.
fn serve_h2c() -> (
    SocketAddr,
    mpsc::Sender<()>,
    mpsc::Receiver<Vec<StagedRequest>>,
    JoinHandle<()>,
) {
    let (addr_tx, addr_rx) = mpsc::channel::<SocketAddr>();
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (req_tx, req_rx) = mpsc::channel::<Vec<StagedRequest>>();
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            addr_tx.send(server.local_addr().expect("addr")).unwrap();

            let mut completions = Vec::new();
            let mut collected: Vec<StagedRequest> = Vec::new();
            let mut stopping = false;
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if !stopping && stop_rx.try_recv().is_ok() {
                    server.shutdown();
                    stopping = true;
                }
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                let mut drained = server.dispatch();
                if !drained.requests.is_empty() {
                    let descriptors: Vec<ResponseDescriptor> = drained
                        .requests
                        .iter()
                        .map(|_| ResponseDescriptor {
                            status: 200,
                            headers: Vec::new(),
                            body: b"ok".to_vec(),
                            sse: false,
                            sse_cell: None,
                        })
                        .collect();
                    server.respond(descriptors.into_iter().map(Some).collect());
                    collected.append(&mut drained.requests);
                }
                if stopping && server.connection_count() == 0 {
                    break;
                }
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
            }
            let _ = req_tx.send(collected);
        })
    });
    (addr_rx.recv().expect("addr"), stop_tx, req_rx, handle)
}

#[test]
fn graceful_shutdown_emits_goaway_naming_the_last_stream() {
    let (addr, stop, _reqs, handle) = serve_h2c();
    let mut client = connect(addr);
    let _ = read_max_concurrent(&mut client);

    write_frame(
        &mut client,
        FRAME_HEADERS,
        FLAG_END_STREAM | FLAG_END_HEADERS,
        1,
        GET_BLOCK,
    );
    client.flush().expect("flush request");
    assert_eq!(read_until_data_end(&mut client, 1), b"ok");

    stop.send(()).expect("stop");
    let frame = loop {
        let frame = read_frame(&mut client);
        if frame.kind == FRAME_GOAWAY {
            break frame;
        }
    };
    assert_eq!(frame.stream, 0, "GOAWAY is connection-scoped");
    assert!(
        frame.payload.len() >= 8,
        "GOAWAY carries last-stream + error"
    );
    let last = u32::from_be_bytes([
        frame.payload[0],
        frame.payload[1],
        frame.payload[2],
        frame.payload[3],
    ]);
    let code = u32::from_be_bytes([
        frame.payload[4],
        frame.payload[5],
        frame.payload[6],
        frame.payload[7],
    ]);
    assert_eq!(last, 1, "GOAWAY names the processed stream");
    assert_eq!(code, 0, "graceful shutdown is NO_ERROR");

    let _ = handle.join();
}

#[test]
fn concurrent_stream_limit_is_advertised_and_refuses_excess() {
    let (addr, stop, _reqs, handle) = serve_h2c();
    let mut client = connect(addr);
    let limit = read_max_concurrent(&mut client);
    assert!(limit > 0, "server advertises MAX_CONCURRENT_STREAMS");

    for i in 0..limit {
        let id = 2 * i + 1;
        write_frame(&mut client, FRAME_HEADERS, FLAG_END_HEADERS, id, GET_BLOCK);
    }
    let excess = 2 * limit + 1;
    write_frame(
        &mut client,
        FRAME_HEADERS,
        FLAG_END_HEADERS,
        excess,
        GET_BLOCK,
    );
    client.flush().expect("flush streams");

    let refused = loop {
        let frame = read_frame(&mut client);
        if frame.kind == FRAME_RST_STREAM && frame.stream == excess {
            break frame;
        }
    };
    let code = u32::from_be_bytes([
        refused.payload[0],
        refused.payload[1],
        refused.payload[2],
        refused.payload[3],
    ]);
    assert_eq!(
        code, REFUSED_STREAM,
        "excess stream is refused, not dropped"
    );

    drop(client);
    stop.send(()).expect("stop");
    let _ = handle.join();
}

#[test]
fn request_trailers_are_preserved_on_the_staged_request() {
    let (addr, stop, reqs, handle) = serve_h2c();
    let mut client = connect(addr);
    let _ = read_max_concurrent(&mut client);

    write_frame(&mut client, FRAME_HEADERS, FLAG_END_HEADERS, 1, POST_BLOCK);
    write_frame(&mut client, FRAME_DATA, 0, 1, b"hello");
    write_frame(
        &mut client,
        FRAME_HEADERS,
        FLAG_END_STREAM | FLAG_END_HEADERS,
        1,
        TRAILER_BLOCK,
    );
    client.flush().expect("flush request");
    assert_eq!(read_until_data_end(&mut client, 1), b"ok");

    stop.send(()).expect("stop");
    let staged = reqs.recv().expect("staged requests");
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].method, "POST");
    assert_eq!(
        staged[0].trailers,
        vec![("x-checksum".to_string(), "abc".to_string())]
    );
    match &staged[0].body {
        crate::server::BodySource::Owned(bytes) => assert_eq!(bytes, b"hello"),
        crate::server::BodySource::Ref(r) => {
            panic!(
                "trailers force a stitched body, got a ref of {} bytes",
                r.len
            )
        }
        crate::server::BodySource::Empty => panic!("body was dropped"),
    }

    drop(client);
    let _ = handle.join();
}
