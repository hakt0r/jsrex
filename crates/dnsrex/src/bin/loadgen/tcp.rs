use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::query::{Rng, Templates};
use crate::stats::Worker;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const IO_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_MESSAGE: usize = 65_535;
const MAX_INBUF: usize = 1 << 20;
const GRACE: Duration = Duration::from_millis(500);
const PIPE_PAUSE: Duration = Duration::from_micros(50);

pub fn spawn(
    config: Config,
    templates: Arc<Templates>,
    barrier: Arc<Barrier>,
    index: usize,
    connections: Arc<AtomicU64>,
) -> JoinHandle<Worker> {
    thread::spawn(move || {
        let mut state = State::new(&config, index);
        barrier.wait();
        let deadline = Instant::now() + config.duration;
        if config.tcp_pipeline > 0 {
            run_pipeline(&mut state, &templates, &config, index, deadline);
        } else {
            run_short(&mut state, &templates, &config, &connections, deadline);
        }
        state.stats
    })
}

struct State {
    start: Instant,
    stats: Worker,
    rng: Rng,
    next_id: u16,
    frame: Vec<u8>,
    body: Vec<u8>,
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
            next_id: seed as u16,
            frame: Vec::with_capacity(256),
            body: vec![0; MAX_MESSAGE],
        }
    }

    fn now_us(&self) -> u64 {
        self.start.elapsed().as_micros() as u64
    }

    fn next_id(&mut self) -> u16 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }
}

fn run_short(
    state: &mut State,
    templates: &Templates,
    config: &Config,
    connections: &AtomicU64,
    deadline: Instant,
) {
    let limit = config.tcp_connections.unwrap_or(u64::MAX);
    while Instant::now() < deadline {
        if connections.fetch_add(1, Ordering::Relaxed) >= limit {
            break;
        }
        let Ok(mut stream) = TcpStream::connect_timeout(&config.addr, CONNECT_TIMEOUT) else {
            state.stats.connect_failures += 1;
            thread::sleep(Duration::from_millis(10));
            continue;
        };
        state.stats.connections += 1;
        prepare(&stream);
        let id = state.next_id();
        build_frame(state, templates, id);
        let sent = state.now_us();
        if let Err(error) = stream.write_all(&state.frame) {
            note_error(&mut state.stats, &error);
            continue;
        }
        state.stats.sent += 1;
        match read_frame(&mut stream, &mut state.body) {
            Ok(length) => {
                let now = state.now_us();
                accept_body(&mut state.stats, &state.body[..length], id, sent, now);
            }
            Err(error) => note_error(&mut state.stats, &error),
        }
    }
}

fn build_frame(state: &mut State, templates: &Templates, id: u16) {
    let packet = templates.pick(&mut state.rng);
    state.frame.clear();
    state.frame.extend_from_slice(&(packet.len() as u16).to_be_bytes());
    state.frame.extend_from_slice(packet);
    state.frame[2..4].copy_from_slice(&id.to_be_bytes());
}

fn prepare(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
}

fn read_frame(stream: &mut TcpStream, body: &mut [u8]) -> io::Result<usize> {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header)?;
    let length = u16::from_be_bytes(header) as usize;
    if length > body.len() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "oversized frame"));
    }
    stream.read_exact(&mut body[..length])?;
    Ok(length)
}

fn accept_body(stats: &mut Worker, body: &[u8], expected: u16, sent: u64, now: u64) {
    if body.len() < 12 {
        stats.short_reads += 1;
        return;
    }
    let id = u16::from_be_bytes([body[0], body[1]]);
    if id != expected {
        stats.mismatched += 1;
        return;
    }
    stats.received += 1;
    stats.record_latency(now.saturating_sub(sent));
    let flags = u16::from_be_bytes([body[2], body[3]]);
    stats.rcodes[(flags & 0x0f) as usize] += 1;
    if flags & 0x0200 != 0 {
        stats.truncated += 1;
    }
}

fn note_error(stats: &mut Worker, error: &io::Error) {
    match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => stats.timeouts += 1,
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe
        | io::ErrorKind::UnexpectedEof => stats.resets += 1,
        _ => stats.errors += 1,
    }
}

struct Pipe {
    stream: TcpStream,
    out: Vec<u8>,
    out_at: usize,
    inbuf: Vec<u8>,
    body_len: Option<usize>,
    sent: Vec<(u16, u64)>,
    next_id: u16,
    alive: bool,
}

impl Pipe {
    fn connect(addr: &SocketAddr, next_id: u16) -> io::Result<Self> {
        let stream = TcpStream::connect_timeout(addr, CONNECT_TIMEOUT)?;
        stream.set_nodelay(true)?;
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            out: Vec::with_capacity(1024),
            out_at: 0,
            inbuf: Vec::with_capacity(1024),
            body_len: None,
            sent: Vec::new(),
            next_id,
            alive: true,
        })
    }

    fn enqueue(&mut self, templates: &Templates, rng: &mut Rng, now: u64) {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let packet = templates.pick(rng);
        let at = self.out.len();
        self.out.extend_from_slice(&(packet.len() as u16).to_be_bytes());
        self.out.extend_from_slice(packet);
        self.out[at + 2..at + 4].copy_from_slice(&id.to_be_bytes());
        self.sent.push((id, now));
    }
}

fn run_pipeline(
    state: &mut State,
    templates: &Templates,
    config: &Config,
    index: usize,
    deadline: Instant,
) {
    let total = config.tcp_connections.unwrap_or(config.workers as u64) as usize;
    let per = total.div_ceil(config.workers);
    let offset = index.saturating_mul(per);
    let count = per.min(total.saturating_sub(offset));
    let mut pipes: Vec<Pipe> = Vec::new();
    for _ in 0..count {
        let next_id = state.next_id();
        match Pipe::connect(&config.addr, next_id) {
            Ok(pipe) => {
                state.stats.connections += 1;
                pipes.push(pipe);
            }
            Err(_) => state.stats.connect_failures += 1,
        }
    }
    if pipes.is_empty() {
        return;
    }
    let timeout_us = config.timeout.as_micros() as u64;
    let depth = config.tcp_pipeline;
    while Instant::now() < deadline {
        let now = state.now_us();
        let stats = &mut state.stats;
        let rng = &mut state.rng;
        for pipe in pipes.iter_mut().filter(|pipe| pipe.alive) {
            flush(pipe, stats);
            pump(pipe, stats, now);
            while pipe.alive && pipe.sent.len() < depth && Instant::now() < deadline {
                pipe.enqueue(templates, rng, now);
                stats.sent += 1;
            }
            flush(pipe, stats);
            sweep(pipe, stats, now, timeout_us);
        }
        if pipes.iter().all(|pipe| !pipe.alive) {
            break;
        }
        thread::sleep(PIPE_PAUSE);
    }
    drain_pipes(&mut pipes, &mut state.stats, config.timeout, state.start);
}

fn drain_pipes(pipes: &mut [Pipe], stats: &mut Worker, timeout: Duration, start: Instant) {
    let end = Instant::now() + timeout.min(GRACE);
    while Instant::now() < end
        && pipes
            .iter()
            .any(|pipe| pipe.alive && !pipe.sent.is_empty())
    {
        let now = start.elapsed().as_micros() as u64;
        for pipe in pipes.iter_mut().filter(|pipe| pipe.alive) {
            flush(pipe, stats);
            pump(pipe, stats, now);
        }
        thread::sleep(Duration::from_micros(100));
    }
    for pipe in pipes {
        stats.timeouts += pipe.sent.len() as u64;
        pipe.sent.clear();
    }
}

fn flush(pipe: &mut Pipe, stats: &mut Worker) {
    while pipe.out_at < pipe.out.len() {
        match pipe.stream.write(&pipe.out[pipe.out_at..]) {
            Ok(0) => {
                pipe.alive = false;
                stats.resets += 1;
                return;
            }
            Ok(written) => pipe.out_at += written,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
            Err(_) => {
                pipe.alive = false;
                stats.resets += 1;
                return;
            }
        }
    }
    pipe.out.clear();
    pipe.out_at = 0;
}

fn pump(pipe: &mut Pipe, stats: &mut Worker, now: u64) {
    let mut chunk = [0u8; 8192];
    for _ in 0..16 {
        match pipe.stream.read(&mut chunk) {
            Ok(0) => {
                pipe.alive = false;
                stats.resets += 1;
                return;
            }
            Ok(length) => parse(pipe, &chunk[..length], stats, now),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => {
                pipe.alive = false;
                stats.resets += 1;
                return;
            }
        }
    }
}

fn parse(pipe: &mut Pipe, data: &[u8], stats: &mut Worker, now: u64) {
    pipe.inbuf.extend_from_slice(data);
    if pipe.inbuf.len() > MAX_INBUF {
        pipe.alive = false;
        pipe.inbuf.clear();
        stats.resets += 1;
        return;
    }
    while let Some(length) = frame_length(pipe) {
        if pipe.inbuf.len() < length {
            break;
        }
        let body: Vec<u8> = pipe.inbuf.drain(..length).collect();
        accept_block(&mut pipe.sent, &body, stats, now);
    }
}

fn frame_length(pipe: &mut Pipe) -> Option<usize> {
    if pipe.body_len.is_none() {
        if pipe.inbuf.len() < 2 {
            return None;
        }
        let header = [pipe.inbuf[0], pipe.inbuf[1]];
        pipe.inbuf.drain(..2);
        pipe.body_len = Some(u16::from_be_bytes(header) as usize);
    }
    let length = pipe.body_len?;
    if pipe.inbuf.len() < length {
        return None;
    }
    pipe.body_len = None;
    Some(length)
}

fn accept_block(sent: &mut Vec<(u16, u64)>, body: &[u8], stats: &mut Worker, now: u64) {
    if body.len() < 12 {
        stats.short_reads += 1;
        return;
    }
    let id = u16::from_be_bytes([body[0], body[1]]);
    let Some(index) = sent.iter().position(|(value, _)| *value == id) else {
        stats.mismatched += 1;
        return;
    };
    let (_, sent_at) = sent.swap_remove(index);
    stats.received += 1;
    stats.record_latency(now.saturating_sub(sent_at));
    let flags = u16::from_be_bytes([body[2], body[3]]);
    stats.rcodes[(flags & 0x0f) as usize] += 1;
    if flags & 0x0200 != 0 {
        stats.truncated += 1;
    }
}

fn sweep(pipe: &mut Pipe, stats: &mut Worker, now: u64, timeout_us: u64) {
    let mut index = 0;
    while index < pipe.sent.len() {
        if now.saturating_sub(pipe.sent[index].1) >= timeout_us {
            pipe.sent.swap_remove(index);
            stats.timeouts += 1;
        } else {
            index += 1;
        }
    }
}
