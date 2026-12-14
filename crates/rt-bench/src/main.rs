//! `rt-bench` — an io_uring HTTP/1.1 keep-alive load generator built on `rt-ring`.
//!
//!   rt-bench <host> <port> <connections> <duration_ms> [depth]
//!
//! `depth` (default 1, or `LG_DEPTH`) is the number of requests kept in flight
//! per connection: `1` is the serial round-trip reference, `>= 2` is HTTP/1.1
//! pipelining (the server-ceiling probe). `LG_THREADS` sets the number of client
//! reactor threads (default `min(8, connections)`).
//!
//! `LG_TLS=1` runs each connection over TLS: handshake in rustls, then the
//! kernel record layer, so the measured loop costs the client almost nothing.
//! `LG_SNI` sets the handshake name, `LG_PATH` the request target.
//!
//! The same binary, mode and depth are used for every runtime under test; run it
//! pinned to its own cores (`taskset`) so it never shares a core with the server.

mod client;
mod scan;
mod tls;

use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let host = args.get(1).cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port: u16 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(18080);
    let connections: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(128);
    let duration_ms: u64 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(5000);
    let depth: u64 = arg_or_env(&args, 5, "LG_DEPTH").unwrap_or(1).max(1);

    let target = resolve(&host, port);
    let (sockaddr, family) = encode(target);
    // Warm the listener so the first connect does not race the accept loop.
    let _ = std::net::TcpStream::connect(target);

    let threads_n = std::env::var("LG_THREADS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(8)
        .clamp(1, connections.max(1));

    let request = request_bytes();
    let tls = std::env::var("LG_TLS").is_ok_and(|value| value != "0");
    let tls_config = if tls {
        match tls::config() {
            Ok(config) => Some(config),
            Err(error) => {
                eprintln!("rt-bench: {error}");
                std::process::exit(2);
            }
        }
    } else {
        None
    };
    let ktls = tls && std::env::var("LG_KTLS").is_ok_and(|value| value != "0");
    let server_name = std::env::var("LG_SNI").unwrap_or_else(|_| "localhost".into());

    let stop = Arc::new(AtomicBool::new(false));
    let reqs = Arc::new(AtomicU64::new(0));
    let errs = Arc::new(AtomicU64::new(0));
    let ready = Arc::new(AtomicU64::new(0));

    let mut spawned = 0u64;
    let mut handles = Vec::new();
    for t in 0..threads_n {
        let count = connections / threads_n + usize::from(t < connections % threads_n);
        if count == 0 {
            continue;
        }
        spawned += 1;
        let cfg = client::Config {
            sockaddr: sockaddr.clone(),
            family,
            count,
            depth,
            request: request.clone(),
            tls: tls_config.clone(),
            ktls,
            server_name: server_name.clone(),
            stop: Arc::clone(&stop),
            reqs: Arc::clone(&reqs),
            errs: Arc::clone(&errs),
            ready: Arc::clone(&ready),
        };
        handles.push(thread::spawn(move || client::run(cfg)));
    }

    let warmup_ms = std::env::var("LG_WARMUP_MS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(15_000);
    let deadline = Instant::now() + Duration::from_millis(warmup_ms);
    while ready.load(Ordering::Acquire) < spawned && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
    }
    let connected = ready.load(Ordering::Acquire);
    if std::env::var_os("LG_DEBUG").is_some() {
        eprintln!(
            "rt-bench: main ready={} ptr={:?} spawned={spawned}",
            connected,
            ready.as_ptr()
        );
    }

    let begin = Instant::now();
    let window_start_ms = epoch_ms();
    let cpu_before = own_ticks();
    thread::sleep(Duration::from_millis(duration_ms));
    let window_end_ms = epoch_ms();
    stop.store(true, Ordering::Relaxed);
    let mut fatal = false;
    let mut lat = vec![0u32; client::LAT_BUCKETS];
    let mut lat_max = 0u64;
    for h in handles {
        match h.join() {
            Ok(Ok((thread_lat, thread_max))) => {
                for (slot, count) in lat.iter_mut().zip(thread_lat) {
                    *slot = slot.saturating_add(count);
                }
                lat_max = lat_max.max(thread_max);
            }
            Ok(Err(e)) => {
                fatal = true;
                eprintln!("rt-bench: client thread failed: {e}");
            }
            Err(_) => {
                fatal = true;
                eprintln!("rt-bench: client thread panicked");
            }
        }
    }

    let seconds = begin.elapsed().as_secs_f64();
    let total = reqs.load(Ordering::Relaxed);
    let errors = errs.load(Ordering::Relaxed);
    let cpu_ticks = own_ticks().saturating_sub(cpu_before);
    let client_us = if total > 0 {
        (cpu_ticks * 10_000) as f64 / total as f64
    } else {
        0.0
    };
    let rps = total as f64 / seconds;
    let mode = match (depth <= 1, tls) {
        (true, false) => "serial",
        (false, false) => "pipeline",
        (true, true) => "serial-tls",
        (false, true) => "pipeline-tls",
    };
    println!(
        "requests={total} seconds={seconds:.3} rps={rps:.0} errors={errors} \
         p50={}us p99={}us max={lat_max}us client_cpu_us={client_us:.1} \
         mode={mode} depth={depth} threads={threads_n} connected={connected}/{spawned} \
         window_start_ms={window_start_ms} window_end_ms={window_end_ms}",
        percentile(&lat, 0.50),
        percentile(&lat, 0.99),
    );
    if fatal {
        // A thread could not start its reactor; the number is not trustworthy.
        eprintln!("rt-bench: incomplete run (see above); the RPS above is invalid");
        std::process::exit(1);
    }
}

/// `LG_PATH` selects the request target, `LG_METHOD` the method and
/// `LG_BODY_SIZE` an `x`-filled body. The request is otherwise fixed so every
/// runtime sees identical bytes.
fn request_bytes() -> Vec<u8> {
    let path = std::env::var("LG_PATH").unwrap_or_else(|_| "/".into());
    let method = std::env::var("LG_METHOD").unwrap_or_else(|_| "GET".into());
    let body: usize = std::env::var("LG_BODY_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: bench\r\nConnection: keep-alive\r\n");
    if body > 0 {
        head.push_str(&format!("Content-Length: {body}\r\n"));
    }
    head.push_str("\r\n");
    let mut out = head.into_bytes();
    out.resize(out.len() + body, b'x');
    out
}

/// Bucket index holding the requested quantile (0 when nothing was measured).
fn percentile(hist: &[u32], q: f64) -> usize {
    let total: u64 = hist.iter().map(|&n| u64::from(n)).sum();
    if total == 0 {
        return 0;
    }
    let want = (total as f64 * q).ceil() as u64;
    let mut seen = 0u64;
    for (bucket, &count) in hist.iter().enumerate() {
        seen += u64::from(count);
        if seen >= want {
            return bucket;
        }
    }
    hist.len() - 1
}

/// This process's own CPU in 10 ms ticks (utime + stime), so the generator can
/// prove it is not the limiter.
fn own_ticks() -> u64 {
    let Ok(stat) = std::fs::read_to_string("/proc/self/stat") else {
        return 0;
    };
    let fields: Vec<&str> = stat[stat.rfind(')').map_or(0, |i| i + 1)..]
        .split_whitespace()
        .collect();
    let utime = fields
        .get(11)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let stime = fields
        .get(12)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    utime + stime
}

/// Wall clock in epoch milliseconds, the unit a harness uses to attribute
/// server CPU to exactly the measured window (not the warm-up).
fn epoch_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn arg_or_env(args: &[String], idx: usize, env: &str) -> Option<u64> {
    args.get(idx)
        .and_then(|s| s.parse().ok())
        .or_else(|| std::env::var(env).ok().and_then(|s| s.parse().ok()))
}

fn resolve(host: &str, port: u16) -> SocketAddr {
    (host, port)
        .to_socket_addrs()
        .ok()
        .and_then(|mut it| it.next())
        .unwrap_or_else(|| SocketAddr::from(([127, 0, 0, 1], port)))
}

/// Raw `sockaddr` bytes for [`rt_ring::Op::Connect`], plus the address family.
fn encode(addr: SocketAddr) -> (Vec<u8>, i32) {
    match addr {
        SocketAddr::V4(a) => {
            let mut b = vec![0u8; 16];
            b[0..2].copy_from_slice(&(libc::AF_INET as u16).to_ne_bytes());
            b[2..4].copy_from_slice(&a.port().to_be_bytes());
            b[4..8].copy_from_slice(&a.ip().octets());
            (b, libc::AF_INET)
        }
        SocketAddr::V6(a) => {
            let mut b = vec![0u8; 28];
            b[0..2].copy_from_slice(&(libc::AF_INET6 as u16).to_ne_bytes());
            b[2..4].copy_from_slice(&a.port().to_be_bytes());
            b[8..24].copy_from_slice(&a.ip().octets());
            (b, libc::AF_INET6)
        }
    }
}
