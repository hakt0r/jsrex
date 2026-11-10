//! A loopback TCP proxy in front of the replica.
//!
//! `block()` drops new connections and shuts down the live ones; `unblock()`
//! heals it. `duplicate_next()` replays the next `POST /_cells` body to the
//! replica on a second connection, exercising idempotent segment apply.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_PENDING: usize = 1 << 20;

struct Shared {
    target: u16,
    blocked: AtomicBool,
    duplicate: AtomicBool,
    delay_ms: AtomicU64,
    upstream_blocked: AtomicBool,
    live: Mutex<Vec<TcpStream>>,
}

pub struct Proxy {
    pub port: u16,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Proxy {
    pub fn start(target: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            target,
            blocked: AtomicBool::new(false),
            duplicate: AtomicBool::new(false),
            delay_ms: AtomicU64::new(0),
            upstream_blocked: AtomicBool::new(false),
            live: Mutex::new(Vec::new()),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let accept = {
            let shared = Arc::clone(&shared);
            let stop = Arc::clone(&stop);
            thread::spawn(move || accept_loop(&listener, &shared, &stop))
        };
        Ok(Self {
            port,
            shared,
            stop,
            accept: Some(accept),
        })
    }

    pub fn block(&self) {
        self.shared.blocked.store(true, Ordering::SeqCst);
        let live = self.shared.live.lock().expect("proxy live sockets");
        for stream in live.iter() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn unblock(&self) {
        self.shared.blocked.store(false, Ordering::SeqCst);
    }

    /// Wait until the healed proxy forwards a request to its target again.
    ///
    /// After `unblock()` the accept loop is live but the owner's link is not;
    /// this is the readiness signal that replaces a fixed post-heal sleep.
    pub fn wait_ready(&self, deadline: Instant) -> crate::support::Check<()> {
        let mut last = String::from("no attempt");
        while Instant::now() < deadline {
            match crate::http::get(self.port, "/health", Duration::from_millis(500)) {
                Ok(reply) if reply.status == 200 => return Ok(()),
                Ok(reply) => last = format!("status {}", reply.status),
                Err(error) => last = error.to_string(),
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(format!(
            "proxy {} never forwarded a request after healing ({last})",
            self.port
        ))
    }

    pub fn duplicate_next(&self) {
        self.shared.duplicate.store(true, Ordering::SeqCst);
    }

    pub fn delay(&self, millis: u64) {
        self.shared.delay_ms.store(millis, Ordering::SeqCst);
    }

    pub fn block_upstream(&self, blocked: bool) {
        self.shared
            .upstream_blocked
            .store(blocked, Ordering::SeqCst);
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let live = self.shared.live.lock().expect("proxy live sockets");
        for stream in live.iter() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        drop(live);
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>, stop: &Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((client, _)) => {
                if shared.blocked.load(Ordering::SeqCst) {
                    let _ = client.shutdown(Shutdown::Both);
                    continue;
                }
                let shared = Arc::clone(shared);
                thread::spawn(move || relay(client, shared));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(_) => return,
        }
    }
}

fn relay(client: TcpStream, shared: Arc<Shared>) {
    let Ok(upstream) = TcpStream::connect(("127.0.0.1", shared.target)) else {
        return;
    };
    if let (Ok(client_handle), Ok(upstream_handle)) = (client.try_clone(), upstream.try_clone()) {
        let mut live = shared.live.lock().expect("proxy live sockets");
        live.push(client_handle);
        live.push(upstream_handle);
    }
    let (Ok(mut source), Ok(mut sink)) = (upstream.try_clone(), client.try_clone()) else {
        return;
    };
    let down = {
        let shared = Arc::clone(&shared);
        thread::spawn(move || pump_down(&mut source, &mut sink, &shared))
    };
    let mut source = client;
    let mut sink = upstream;
    pump_up(&mut source, &mut sink, &shared);
    drop(down);
}

fn pump_down(source: &mut TcpStream, sink: &mut TcpStream, shared: &Arc<Shared>) {
    let mut buffer = [0u8; 16384];
    loop {
        match source.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                pause_delay(shared);
                if sink.write_all(&buffer[..read]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = sink.shutdown(Shutdown::Write);
}

fn pump_up(source: &mut TcpStream, sink: &mut TcpStream, shared: &Arc<Shared>) {
    let mut parser = Parser::default();
    let mut buffer = [0u8; 16384];
    loop {
        match source.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if shared.upstream_blocked.load(Ordering::SeqCst) {
                    let _ = source.shutdown(Shutdown::Both);
                    let _ = sink.shutdown(Shutdown::Both);
                    break;
                }
                pause_delay(shared);
                if sink.write_all(&buffer[..read]).is_err() {
                    break;
                }
                parser.feed(&buffer[..read], shared);
            }
        }
    }
    let _ = sink.shutdown(Shutdown::Write);
}

fn pause_delay(shared: &Shared) {
    let millis = shared.delay_ms.load(Ordering::SeqCst);
    if millis > 0 {
        thread::sleep(Duration::from_millis(millis));
    }
}

#[derive(Default)]
struct Parser {
    pending: Vec<u8>,
}

impl Parser {
    fn feed(&mut self, chunk: &[u8], shared: &Arc<Shared>) {
        self.pending.extend_from_slice(chunk);
        while let Some(head_end) = find(&self.pending, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&self.pending[..head_end]).to_string();
            let total = head_end + 4 + content_length(&head);
            if self.pending.len() < total {
                return;
            }
            let request: Vec<u8> = self.pending.drain(..total).collect();
            let duplicate = is_cell_post(&head) && shared.duplicate.swap(false, Ordering::SeqCst);
            if duplicate {
                let target = shared.target;
                thread::spawn(move || replay(&request, target));
            }
        }
        if self.pending.len() > MAX_PENDING {
            self.pending.clear();
        }
    }
}

fn replay(request: &[u8], target: u16) {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", target)) else {
        return;
    };
    let _ = stream.write_all(request);
    let _ = stream.flush();
    let _ = stream.set_read_timeout(Some(Duration::from_millis(750)));
    let deadline = Instant::now() + Duration::from_millis(750);
    let mut scratch = [0u8; 4096];
    while Instant::now() < deadline {
        match stream.read(&mut scratch) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn content_length(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0)
}

fn is_cell_post(head: &str) -> bool {
    let mut parts = head.lines().next().unwrap_or_default().split_whitespace();
    parts.next() == Some("POST") && parts.next() == Some("/_cells")
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
