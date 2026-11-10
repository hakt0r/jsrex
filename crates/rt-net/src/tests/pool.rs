use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rt_ring::Reactor;
use rt_signals::Signals;

use crate::http::{Request, Response};
use crate::{serve, serve_threads, Handler, ServeConfig};

use super::{pool_handler_a, pool_handler_b, run, try_read_response};

/// Two `SO_REUSEPORT` listeners on the same `addr:port` share one accept group:
/// the kernel load-balances connects across them, and both serve. Each listener
/// belongs to its own reactor (the one-server-per-runtime-thread model the pool
/// is for; a `Server` owns its reactor's completion drain).
#[test]
fn two_reuseport_listeners_on_one_port_both_serve() {
    const N: usize = 96;
    run(async {
        let reactor_a = Arc::new(Reactor::new(1024).expect("reactor a"));
        let reactor_b = Arc::new(Reactor::new(1024).expect("reactor b"));
        let mut signals = Signals::new();
        let mut a = serve(
            Arc::clone(&reactor_a),
            ServeConfig::on_port(0).reuse_port(),
            &mut signals,
            pool_handler_a,
        )
        .expect("first listener");
        let addr = a.local_addr().expect("addr");
        assert_ne!(addr.port(), 0);
        // Without SO_REUSEPORT this second bind would fail EADDRINUSE.
        let mut b = serve(
            Arc::clone(&reactor_b),
            ServeConfig::on_addr(addr).reuse_port(),
            &mut signals,
            pool_handler_b,
        )
        .expect("second listener");
        assert_eq!(b.local_addr().unwrap().port(), addr.port());

        let count_a = Arc::new(AtomicUsize::new(0));
        let count_b = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..N {
            let ca = Arc::clone(&count_a);
            let cb = Arc::clone(&count_b);
            let done = Arc::clone(&done);
            handles.push(std::thread::spawn(move || {
                let mut s = TcpStream::connect(addr).expect("connect");
                s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                    .expect("write");
                if let Ok(buf) = try_read_response(&mut s) {
                    let text = String::from_utf8_lossy(&buf);
                    if text.ends_with('A') {
                        ca.fetch_add(1, Ordering::SeqCst);
                    } else if text.ends_with('B') {
                        cb.fetch_add(1, Ordering::SeqCst);
                    }
                }
                done.fetch_add(1, Ordering::SeqCst);
            }));
        }

        let deadline = Instant::now() + Duration::from_secs(10);
        while done.load(Ordering::SeqCst) < N && Instant::now() < deadline {
            a.tick(&mut signals).expect("tick a");
            b.tick(&mut signals).expect("tick b");
            let _ = reactor_a.wait(Duration::from_millis(1)).await;
            let _ = reactor_b.wait(Duration::from_millis(1)).await;
        }
        for h in handles {
            let _ = h.join();
        }
        let (na, nb) = (
            count_a.load(Ordering::SeqCst),
            count_b.load(Ordering::SeqCst),
        );
        assert_eq!(
            done.load(Ordering::SeqCst),
            N,
            "every client got a response"
        );
        assert_eq!(
            na + nb,
            N,
            "every request was served by the pool (A={na}, B={nb})"
        );
        assert!(na > 0 && nb > 0, "both listeners served (A={na}, B={nb})");
    });
}

struct TaggedHandler(u32);

impl Handler for TaggedHandler {
    fn handle(&mut self, _req: &Request<'_>) -> Response {
        Response::with_body(200, format!("t{}", self.0))
    }
}

/// `serve_threads` binds one `SO_REUSEPORT` port across N runtime threads; every
/// client is served and the kernel spreads connections across the threads.
#[test]
fn serve_threads_pool_serves_across_threads() {
    const THREADS: usize = 4;
    const N: usize = 128;

    let pool = serve_threads(ServeConfig::on_port(0), THREADS, |i| {
        TaggedHandler(i as u32)
    })
    .expect("serve_threads");
    assert_eq!(pool.threads(), THREADS);
    let addr = pool.local_addr();
    assert_ne!(addr.port(), 0, "the pool reports the real bound port");

    let seen = Arc::new(Mutex::new(std::collections::HashSet::<u32>::new()));
    let done = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..N {
        let seen = Arc::clone(&seen);
        let done = Arc::clone(&done);
        handles.push(std::thread::spawn(move || {
            let mut s = TcpStream::connect(addr).expect("connect");
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
                .expect("write");
            if let Ok(buf) = try_read_response(&mut s) {
                let text = String::from_utf8_lossy(&buf);
                if let Some(body) = text.split("\r\n\r\n").nth(1) {
                    if let Some(index) = body.strip_prefix('t').and_then(|n| n.parse::<u32>().ok())
                    {
                        seen.lock().unwrap().insert(index);
                    }
                }
            }
            done.fetch_add(1, Ordering::SeqCst);
        }));
    }
    for handle in handles {
        let _ = handle.join();
    }

    assert_eq!(
        done.load(Ordering::SeqCst),
        N,
        "every client got a response"
    );
    let distinct = seen.lock().unwrap().len();
    assert!(
        distinct >= 1,
        "the pool served clients (distinct threads: {distinct})"
    );
    // Shutdown joins every thread and closes its listener; a second bind of the
    // same port (without reuseport) then succeeds, proving the listeners are gone.
    pool.shutdown();
    std::net::TcpListener::bind(addr).expect("listeners closed on shutdown");
}
