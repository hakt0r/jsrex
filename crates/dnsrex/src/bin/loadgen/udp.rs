use std::io;
use std::net::UdpSocket;
use std::sync::{Arc, Barrier};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};

use crate::config::Config;
use crate::query::{Rng, Templates};
use crate::stats::Worker;

const ID_SPACE: usize = 65_536;
const RECV_BUF: usize = 65_535;
const SWEEP: Duration = Duration::from_millis(10);
const LOOP_PAUSE: Duration = Duration::from_millis(1);
const GRACE: Duration = Duration::from_millis(500);

pub fn spawn(
    config: Config,
    templates: Arc<Templates>,
    barrier: Arc<Barrier>,
    index: usize,
) -> JoinHandle<Worker> {
    thread::spawn(move || {
        let mut state = State::new(&config, index);
        let socket = connect_udp(&config.addr);
        barrier.wait();
        let Ok(socket) = socket else {
            state.stats.errors += 1;
            return state.stats;
        };
        let deadline = Instant::now() + config.duration;
        let mut recv = vec![0u8; RECV_BUF];
        match config.inflight {
            Some(depth) => run_inflight(
                &socket,
                &mut state,
                &templates,
                &mut recv,
                depth,
                config.timeout,
                deadline,
            ),
            None => run_paced(&socket, &mut state, &templates, &mut recv, &config, deadline),
        }
        state.finish(&socket, &mut recv, config.timeout);
        state.stats
    })
}

struct State {
    start: Instant,
    stats: Worker,
    rng: Rng,
    sent_at: Vec<u64>,
    in_flight: Vec<bool>,
    outstanding: Vec<u16>,
    next_id: u16,
    packet: Vec<u8>,
}

impl State {
    fn new(config: &Config, index: usize) -> Self {
        let seed = config
            .seed
            .wrapping_add((index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        Self {
            start: Instant::now(),
            stats: Worker::default(),
            rng: Rng::new(seed),
            sent_at: vec![0; ID_SPACE],
            in_flight: vec![false; ID_SPACE],
            outstanding: Vec::with_capacity(1024),
            next_id: seed as u16,
            packet: Vec::with_capacity(256),
        }
    }

    fn now_us(&self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }

    fn send(&mut self, socket: &UdpSocket, templates: &Templates) -> bool {
        let Some(id) = self.alloc_id() else {
            return false;
        };
        let template = templates.pick(&mut self.rng);
        self.packet.clear();
        self.packet.extend_from_slice(template);
        self.packet[0..2].copy_from_slice(&id.to_be_bytes());
        let now = self.now_us();
        match socket.send(&self.packet) {
            Ok(_) => {
                self.sent_at[id as usize] = now;
                self.in_flight[id as usize] = true;
                self.outstanding.push(id);
                self.stats.sent += 1;
                true
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => false,
            Err(_) => {
                self.stats.errors += 1;
                false
            }
        }
    }

    fn alloc_id(&mut self) -> Option<u16> {
        for _ in 0..ID_SPACE {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1);
            if !self.in_flight[id as usize] {
                return Some(id);
            }
        }
        None
    }

    fn handle(&mut self, message: &[u8], now: u64) {
        if message.len() < 12 {
            self.stats.short_reads += 1;
            return;
        }
        let id = u16::from_be_bytes([message[0], message[1]]);
        if !self.in_flight[id as usize] {
            self.stats.mismatched += 1;
            return;
        }
        self.complete(id, now);
        let flags = u16::from_be_bytes([message[2], message[3]]);
        self.stats.rcodes[(flags & 0x0f) as usize] += 1;
        if flags & 0x0200 != 0 {
            self.stats.truncated += 1;
        }
    }

    fn complete(&mut self, id: u16, now: u64) {
        let sent = self.sent_at[id as usize];
        self.stats.record_latency(now.saturating_sub(sent));
        self.in_flight[id as usize] = false;
        if let Some(index) = self.outstanding.iter().position(|&value| value == id) {
            self.outstanding.swap_remove(index);
        }
        self.stats.received += 1;
    }

    fn sweep(&mut self, now: u64, timeout_us: u64) {
        let mut index = 0;
        while index < self.outstanding.len() {
            let id = self.outstanding[index] as usize;
            if now.saturating_sub(self.sent_at[id]) >= timeout_us {
                self.in_flight[id] = false;
                self.outstanding.swap_remove(index);
                self.stats.timeouts += 1;
            } else {
                index += 1;
            }
        }
    }

    fn finish(&mut self, socket: &UdpSocket, recv: &mut [u8], timeout: Duration) {
        let end = Instant::now() + timeout.min(GRACE);
        let _ = socket.set_nonblocking(true);
        while !self.outstanding.is_empty() && Instant::now() < end {
            match socket.recv(recv) {
                Ok(length) => {
                    let now = self.now_us();
                    self.handle(&recv[..length], now);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_micros(100));
                }
                Err(_) => break,
            }
        }
        for id in self.outstanding.drain(..) {
            self.in_flight[id as usize] = false;
            self.stats.timeouts += 1;
        }
    }
}

fn run_paced(
    socket: &UdpSocket,
    state: &mut State,
    templates: &Templates,
    recv: &mut [u8],
    config: &Config,
    deadline: Instant,
) {
    let _ = socket.set_nonblocking(false);
    let _ = socket.set_read_timeout(Some(LOOP_PAUSE));
    let _ = socket.set_write_timeout(Some(Duration::from_millis(100)));
    let rate = config.qps as f64 / config.workers as f64;
    let mut tokens = 0.0f64;
    let mut last = Instant::now();
    let mut last_sweep = Instant::now();
    let timeout_us = config.timeout.as_micros() as u64;
    while Instant::now() < deadline {
        let now = Instant::now();
        let elapsed = now.duration_since(last);
        last = now;
        tokens += rate * elapsed.as_secs_f64();
        tokens = tokens.min(rate * 0.1 + 1.0);
        let budget = tokens.floor() as usize;
        tokens -= budget as f64;
        for _ in 0..budget {
            if !state.send(socket, templates) {
                break;
            }
        }
        receive_until(socket, state, recv, last + LOOP_PAUSE);
        if last_sweep.elapsed() >= SWEEP {
            let now = state.now_us();
            state.sweep(now, timeout_us);
            last_sweep = Instant::now();
        }
    }
}

fn run_inflight(
    socket: &UdpSocket,
    state: &mut State,
    templates: &Templates,
    recv: &mut [u8],
    depth: usize,
    timeout: Duration,
    deadline: Instant,
) {
    let _ = socket.set_nonblocking(false);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(1)));
    let _ = socket.set_write_timeout(Some(Duration::from_millis(100)));
    let timeout_us = timeout.as_micros() as u64;
    while Instant::now() < deadline {
        while state.outstanding.len() < depth {
            if !state.send(socket, templates) {
                break;
            }
        }
        match socket.recv(recv) {
            Ok(length) => {
                let now = state.now_us();
                state.handle(&recv[..length], now);
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(_) => state.stats.errors += 1,
        }
        let now = state.now_us();
        state.sweep(now, timeout_us);
    }
}

fn receive_until(socket: &UdpSocket, state: &mut State, recv: &mut [u8], until: Instant) {
    while Instant::now() < until {
        match socket.recv(recv) {
            Ok(length) => {
                let now = state.now_us();
                state.handle(&recv[..length], now);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => return,
            Err(_) => {
                state.stats.errors += 1;
                return;
            }
        }
    }
}

fn connect_udp(addr: &std::net::SocketAddr) -> io::Result<UdpSocket> {
    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    let _ = socket.set_recv_buffer_size(4 * 1024 * 1024);
    let _ = socket.set_send_buffer_size(1024 * 1024);
    socket.set_nonblocking(true)?;
    socket.connect(&(*addr).into())?;
    Ok(socket.into())
}
