//! Persistent h2c sessions: sequential reuse, large bodies, and recovery after
//! a server GOAWAY.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::client;
use crate::server::{self, ResponseDescriptor, ServeConfig};

use super::run;

/// Drive a cleartext server until `stop`, responding to every request with
/// `body`, and recording the highest live-connection count observed.
fn serve_counting(
    body: Vec<u8>,
) -> (
    SocketAddr,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
    JoinHandle<()>,
) {
    let (addr_tx, addr_rx) = std::sync::mpsc::channel::<SocketAddr>();
    let handled = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let (handled_srv, peak_srv, stop_srv) =
        (Arc::clone(&handled), Arc::clone(&peak), Arc::clone(&stop));
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            addr_tx
                .send(server.local_addr().expect("addr"))
                .expect("send addr");

            let mut completions = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !stop_srv.load(Ordering::SeqCst) && Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                let drained = server.dispatch();
                if !drained.requests.is_empty() {
                    handled_srv.fetch_add(drained.requests.len(), Ordering::SeqCst);
                    let descriptors: Vec<ResponseDescriptor> = drained
                        .requests
                        .iter()
                        .map(|_| ResponseDescriptor {
                            status: 200,
                            headers: vec![("content-length".to_string(), body.len().to_string())],
                            body: body.clone(),
                            sse: false,
                            sse_cell: None,
                        })
                        .collect();
                    server.respond(descriptors.into_iter().map(Some).collect());
                }
                peak_srv.fetch_max(server.connection_count() as usize, Ordering::SeqCst);
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
            }
        })
    });
    (addr_rx.recv().expect("addr"), handled, peak, stop, handle)
}

async fn settle(handled: &AtomicUsize, want: usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while handled.load(Ordering::SeqCst) < want && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        handled.load(Ordering::SeqCst) >= want,
        "server answered only {} of {want}",
        handled.load(Ordering::SeqCst)
    );
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

#[test]
fn sequential_h2c_requests_reuse_one_connection() {
    let body = b"pong".to_vec();
    let (addr, handled, peak, stop, handle) = serve_counting(body.clone());
    let client_handled = Arc::clone(&handled);
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        for i in 0..8 {
            let request =
                rt_net::FetchRequest::get(format!("http://127.0.0.1:{}/{}", addr.port(), i));
            let response = client::fetch_h2c(&reactor, &request, Some(addr))
                .await
                .expect("fetch");
            assert_eq!(response.status, 200);
            assert_eq!(response.body_bytes(&reactor), body);
        }
        settle(&client_handled, 8).await;
        assert_eq!(
            peak.load(Ordering::SeqCst),
            1,
            "one connection served all requests"
        );
        client::close_idle(&reactor);
    });
    stop.store(true, Ordering::SeqCst);
    handle.join().expect("server thread");
}

#[test]
fn large_body_survives_reused_connection() {
    let body = pattern(256 * 1024);
    let (addr, handled, peak, stop, handle) = serve_counting(body.clone());
    let client_handled = Arc::clone(&handled);
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        for i in 0..3 {
            let request =
                rt_net::FetchRequest::get(format!("http://127.0.0.1:{}/big/{i}", addr.port()));
            let response = client::fetch_h2c(&reactor, &request, Some(addr))
                .await
                .expect("fetch");
            assert_eq!(response.body_bytes(&reactor), body, "body {i} intact");
        }
        settle(&client_handled, 3).await;
        assert_eq!(
            peak.load(Ordering::SeqCst),
            1,
            "large bodies reuse the connection"
        );
        client::close_idle(&reactor);
    });
    stop.store(true, Ordering::SeqCst);
    handle.join().expect("server thread");
}

#[test]
fn streaming_requests_reuse_one_connection() {
    let body = b"streamed".to_vec();
    let (addr, handled, peak, stop, handle) = serve_counting(body.clone());
    let client_handled = Arc::clone(&handled);
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        for i in 0..4 {
            let request =
                rt_net::FetchRequest::get(format!("http://127.0.0.1:{}/s{i}", addr.port()));
            let started = client::start_h2c_stream(&reactor, &request, Some(addr))
                .await
                .expect("start stream");
            let mut out = Vec::new();
            loop {
                let pulled = rt_net::pull_stream(started.id).await.expect("pull");
                for chunk in pulled.chunks {
                    if let rt_net::Chunk::Owned(bytes) = chunk {
                        out.extend_from_slice(&bytes);
                    }
                }
                if pulled.done {
                    break;
                }
            }
            assert_eq!(out, body, "stream {i} intact");
        }
        settle(&client_handled, 4).await;
        assert_eq!(
            peak.load(Ordering::SeqCst),
            1,
            "streams reuse the connection"
        );
        client::close_idle(&reactor);
    });
    stop.store(true, Ordering::SeqCst);
    handle.join().expect("server thread");
}

const FRAME_DATA: u8 = 0x0;
const FRAME_HEADERS: u8 = 0x1;
const FRAME_SETTINGS: u8 = 0x4;
const FRAME_GOAWAY: u8 = 0x7;
const FLAG_END_STREAM: u8 = 0x1;
const FLAG_END_HEADERS: u8 = 0x4;

fn write_frame(stream: &mut TcpStream, kind: u8, flags: u8, id: u32, payload: &[u8]) {
    let len = payload.len() as u32;
    let mut head = [0u8; 9];
    head[0] = (len >> 16) as u8;
    head[1] = (len >> 8) as u8;
    head[2] = len as u8;
    head[3] = kind;
    head[4] = flags;
    head[5..].copy_from_slice(&(id & 0x7fff_ffff).to_be_bytes());
    stream.write_all(&head).expect("frame head");
    stream.write_all(payload).expect("frame payload");
}

fn read_frame(stream: &mut TcpStream) {
    let mut head = [0u8; 9];
    stream.read_exact(&mut head).expect("frame head");
    let len = ((head[0] as usize) << 16) | ((head[1] as usize) << 8) | head[2] as usize;
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).expect("frame payload");
}

/// A raw h2c server: answers one request per connection and sends GOAWAY on the
/// first connection, then accepts a second one.
fn serve_goaway_once() -> (SocketAddr, Arc<AtomicUsize>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let accepts = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepts);
    let handle = std::thread::spawn(move || {
        for round in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept");
            count.fetch_add(1, Ordering::SeqCst);
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            write_frame(&mut stream, FRAME_SETTINGS, 0, 0, &[]);
            let mut preface = [0u8; 24];
            stream.read_exact(&mut preface).expect("preface");
            read_frame(&mut stream);
            read_frame(&mut stream);
            write_frame(&mut stream, FRAME_HEADERS, FLAG_END_HEADERS, 1, &[0x88]);
            write_frame(&mut stream, FRAME_DATA, FLAG_END_STREAM, 1, b"ok");
            if round == 0 {
                let mut goaway = [0u8; 8];
                goaway[..4].copy_from_slice(&1u32.to_be_bytes());
                write_frame(&mut stream, FRAME_GOAWAY, 0, 0, &goaway);
                stream.flush().expect("flush");
                stream.shutdown(Shutdown::Write).expect("shutdown");
            }
            stream.flush().expect("flush");
            let mut sink = [0u8; 64];
            let _ = stream.read(&mut sink);
        }
    });
    (addr, accepts, handle)
}

fn cpu_time() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

fn serve_stalled() -> (SocketAddr, Arc<AtomicBool>, JoinHandle<()>) {
    let (addr_tx, addr_rx) = std::sync::mpsc::channel::<SocketAddr>();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        run(async move {
            let reactor = Arc::new(Reactor::new(256).expect("server reactor"));
            let mut signals = Signals::new();
            let config = ServeConfig::on_port(0).plaintext();
            let mut server =
                server::serve(Arc::clone(&reactor), config, &mut signals).expect("serve");
            addr_tx
                .send(server.local_addr().expect("addr"))
                .expect("send addr");
            let mut completions = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !stop_srv.load(Ordering::SeqCst) && Instant::now() < deadline {
                completions.clear();
                reactor.drain(&mut completions);
                server.tick(&mut signals, &completions).expect("tick");
                let _ = server.dispatch();
                reactor.wait(Duration::from_millis(2)).await.expect("wait");
            }
        })
    });
    (addr_rx.recv().expect("addr"), stop, handle)
}

#[test]
fn abandoned_stalled_sessions_leave_the_reactor_quiet() {
    let (addr, stop, handle) = serve_stalled();
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        for i in 0..20 {
            let mut request =
                rt_net::FetchRequest::get(format!("http://127.0.0.1:{}/stall/{i}", addr.port()));
            request.timeout = Duration::from_millis(20);
            let result = client::start_h2c_stream(&reactor, &request, Some(addr)).await;
            assert!(result.is_err(), "the stalled server must time out");
        }
        client::close_idle(&reactor);
        assert!(
            reactor.watched_ops() <= 1,
            "abandoned sessions leaked {} watched ops",
            reactor.watched_ops()
        );
        assert!(
            reactor.retained_completions() <= 1,
            "abandoned sessions leaked {} parked completions",
            reactor.retained_completions()
        );

        let mut sink = Vec::new();
        for _ in 0..3 {
            reactor.drain(&mut sink);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let wall = Instant::now();
        let cpu = cpu_time();
        for _ in 0..4 {
            reactor.wait(Duration::from_millis(50)).await.expect("wait");
        }
        let wall = wall.elapsed();
        let cpu = cpu_time() - cpu;
        assert!(
            wall >= Duration::from_millis(190),
            "wait returned early: {wall:?}"
        );
        assert!(
            cpu < wall / 2,
            "idle wait burned cpu: wall={wall:?} cpu={cpu:?}"
        );
    });
    stop.store(true, Ordering::SeqCst);
    handle.join().expect("server thread");
}

#[test]
fn goaway_forces_a_fresh_connection() {
    let (addr, accepts, handle) = serve_goaway_once();
    run(async move {
        let reactor = Arc::new(Reactor::new(128).expect("client reactor"));
        for i in 0..2 {
            let request =
                rt_net::FetchRequest::get(format!("http://127.0.0.1:{}/{i}", addr.port()));
            let response = client::fetch_h2c(&reactor, &request, Some(addr))
                .await
                .expect("fetch after goaway");
            assert_eq!(response.status, 200);
            assert_eq!(response.body_bytes(&reactor), b"ok");
        }
        client::close_idle(&reactor);
    });
    assert_eq!(
        accepts.load(Ordering::SeqCst),
        2,
        "GOAWAY poisons the session"
    );
    handle.join().expect("server thread");
}
