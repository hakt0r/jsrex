//! An io_uring HTTP/1.1 keep-alive client, built on `rt-ring`.
//!
//! Like the server, the client speaks the ring end to end: sockets are connected
//! with `Op::Connect`, receive with multishot `Op::Recv` into the reactor's
//! provided-buffer ring, and transmit with `Op::Send` straight out of an arena.
//! Response bytes are parsed in place in the receive arena — nothing is copied on
//! the hot path, and there is no per-request allocation.
//!
//! One thread drives many connections on one reactor. `depth` is the number of
//! requests kept in flight per connection: `depth == 1` is the serial RTT
//! reference, `depth >= 2` is HTTP/1.1 pipelining.
//!
//! With `Config::tls` set, each socket handshakes in rustls and then keeps the
//! record layer in userspace (see [`crate::tls`]). `LG_KTLS=1` hands the keys to
//! the kernel instead and reads with the one-shot `Op::RecvOne`, because a
//! multishot provided-buffer read does not complete on a kTLS socket.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{ArenaId, BufRef, Completion, FdRef, Op, OpId, Reactor};
use rustls::{ClientConfig, ClientConnection};

use crate::scan::scan;

/// Per-microsecond round-trip histogram cap (65 ms at 1 µs buckets).
pub const LAT_BUCKETS: usize = 65_536;

const RX_SLOT: usize = 2_048;
const TX_SLOT: usize = 2_048;
const ENTRIES: u32 = 2_048;
const ENOBUFS: i32 = 105;
const IPPROTO_TCP: i32 = 6;

/// Most plaintext rustls will buffer before it must emit records.
const TLS_CHUNK: usize = 16 * 1024;

/// Everything a client thread needs; shared counters are touched from `main`.
pub struct Config {
    pub sockaddr: Vec<u8>,
    pub family: i32,
    pub count: usize,
    pub depth: u64,
    pub request: Vec<u8>,
    pub tls: Option<Arc<ClientConfig>>,
    pub ktls: bool,
    pub server_name: String,
    pub stop: Arc<AtomicBool>,
    pub reqs: Arc<AtomicU64>,
    pub errs: Arc<AtomicU64>,
    /// Bumped once every connection has connected (and handshaken, if TLS).
    pub ready: Arc<AtomicU64>,
}

pub(crate) struct Conn {
    fd: RawFd,
    recv_op: Option<OpId>,
    send_op: Option<OpId>,
    tx_slot: u32,
    rx_slot: u32,
    produced: u64,
    answered: u64,
    /// Partial response left over when one spans receive buffers.
    leftover: Vec<u8>,
    /// A live rustls connection; `None` after a kTLS handoff.
    tls: Option<Box<ClientConnection>>,
    /// The socket was handed to the kernel record layer.
    ktls: bool,
    closed: bool,
    /// When the single in-flight request was written (`depth == 1`).
    sent_at: Option<Instant>,
    /// Bytes of the current transmit batch already accepted by the kernel.
    send_len: usize,
    sent: usize,
}

struct Client {
    reactor: Reactor,
    /// The external arena registered over `tx_mem`.
    tx: ArenaId,
    /// Base of the transmit memory (`TX_SLOT`-sized slots), registered external
    /// so the kernel reads it for `Send` without pinning it against memlock.
    tx_base: *mut u8,
    /// The provided-buffer arena; also the fixed receive slot per kTLS socket.
    rx: ArenaId,
    conns: Vec<Conn>,
    ops: HashMap<OpId, usize>,
    comps: Vec<Completion>,
    refs: Vec<BufRef>,
    plain_scratch: Vec<u8>,
    depth: u64,
    request: Vec<u8>,
    /// Transmit slot size; a request with a body may exceed the default.
    tx_slot_size: usize,
    tls: Option<Arc<ClientConfig>>,
    ktls: bool,
    server_name: String,
    pending: usize,
    lat: Vec<u32>,
    lat_max: u64,
    cfg: Config,
}

/// Drive `cfg.count` connections at the given pipelining `depth` until `stop`.
pub fn run(cfg: Config) -> io::Result<(Vec<u32>, u64)> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let _guard = rt.enter();
    let reactor = Reactor::new(ENTRIES)?;
    let count = cfg.count;
    let tx_slot_size = cfg.request.len().max(TX_SLOT).next_power_of_two();
    let rx_count = count.next_power_of_two().clamp(32, 8192);
    let rx = reactor.register_arena(RX_SLOT, rx_count)?;
    let tx_count = count.next_power_of_two().max(8);
    // Leaked on purpose: the kernel may still read it for a `Send` in flight at
    // shutdown, so it must outlive the reactor.
    let tx_mem: &'static mut [u8] =
        Box::leak(vec![0u8; tx_count * tx_slot_size].into_boxed_slice());
    let tx = reactor.register_external(tx_mem.as_ptr(), tx_mem.len());
    let tx_base = tx_mem.as_mut_ptr();

    let mut cl = Client {
        reactor,
        tx,
        tx_base,
        rx,
        conns: Vec::with_capacity(count),
        ops: HashMap::with_capacity(count * 2),
        comps: Vec::with_capacity(ENTRIES as usize),
        refs: Vec::new(),
        plain_scratch: Vec::new(),
        depth: cfg.depth,
        request: cfg.request.clone(),
        tx_slot_size,
        tls: cfg.tls.clone(),
        ktls: cfg.ktls,
        server_name: cfg.server_name.clone(),
        pending: count,
        lat: vec![0; LAT_BUCKETS],
        lat_max: 0,
        cfg,
    };
    for i in 0..count {
        let fd = make_socket(cl.cfg.family)?;
        cl.conns.push(Conn {
            fd,
            recv_op: None,
            send_op: None,
            tx_slot: i as u32,
            rx_slot: i as u32,
            produced: 0,
            answered: 0,
            leftover: Vec::new(),
            tls: None,
            ktls: false,
            closed: false,
            sent_at: None,
            send_len: 0,
            sent: 0,
        });
    }
    debug_assert!(tx >= 0x4000_0000u32);

    let sockaddr = cl.cfg.sockaddr.clone();
    rt.block_on(async {
        cl.submit_connects(&sockaddr);
        while !cl.cfg.stop.load(Ordering::Relaxed) {
            let _ = cl.reactor.wait(Duration::from_millis(100)).await;
            cl.comps.clear();
            cl.reactor.drain(&mut cl.comps);
            cl.service();
        }
    });

    for c in &cl.conns {
        // SAFETY: `c.fd` is a socket this process created and has not closed.
        unsafe { libc::close(c.fd) };
    }
    Ok((cl.lat, cl.lat_max))
}

fn make_socket(family: i32) -> io::Result<RawFd> {
    // SAFETY: a plain `socket(2)` call with constant arguments.
    let fd = unsafe {
        libc::socket(
            family,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let one: libc::c_int = 1;
    // SAFETY: `fd` is a valid socket and `one` is a live `c_int`.
    unsafe {
        libc::setsockopt(
            fd,
            IPPROTO_TCP,
            libc::TCP_NODELAY,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as u32,
        );
    }
    Ok(fd)
}

/// ACK received data immediately instead of on the 40 ms delayed-ACK timer. A
/// pipelining client sends no payload of its own for the ACK to ride, so without
/// this its delayed ACKs can stall the server's window. Re-armed after each read.
fn quickack(fd: RawFd) {
    let one: libc::c_int = 1;
    // SAFETY: `fd` is a valid socket and `one` is a live `c_int`.
    unsafe {
        libc::setsockopt(
            fd,
            IPPROTO_TCP,
            libc::TCP_QUICKACK,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as u32,
        );
    }
}

impl Client {
    fn submit_connects(&mut self, sockaddr: &[u8]) {
        for idx in 0..self.conns.len() {
            let fd = self.conns[idx].fd;
            let op = self.reactor.submit(Op::Connect {
                fd: FdRef::raw(fd),
                addr: sockaddr.to_vec(),
            });
            self.track(idx, op);
        }
    }

    fn service(&mut self) {
        let n = self.comps.len();
        for i in 0..n {
            let cmp = self.comps[i];
            let Some(&idx) = self.ops.get(&cmp.op) else {
                continue;
            };
            if idx >= self.conns.len() {
                continue;
            }
            if self.conns[idx].recv_op == Some(cmp.op) {
                self.on_recv(idx, cmp);
            } else if self.conns[idx].send_op == Some(cmp.op) {
                self.conns[idx].send_op = None;
                self.ops.remove(&cmp.op);
                let moved = cmp.result.max(0) as usize;
                if std::env::var_os("LG_DEBUG").is_some() {
                    eprintln!(
                        "rt-bench: conn {idx} send done result={} moved={moved}/{}",
                        cmp.result, self.conns[idx].send_len
                    );
                }
                self.conns[idx].sent += moved;
                if self.conns[idx].sent < self.conns[idx].send_len {
                    self.submit_remainder(idx);
                } else {
                    self.conns[idx].sent = 0;
                    self.maybe_send(idx);
                }
            } else {
                self.on_connect(idx, cmp);
            }
        }
    }

    fn on_connect(&mut self, idx: usize, cmp: Completion) {
        self.ops.remove(&cmp.op);
        if cmp.result != 0 {
            if std::env::var_os("LG_DEBUG").is_some() {
                eprintln!("rt-bench: conn {idx} connect result={}", cmp.result);
            }
            self.fail();
            self.conns[idx].closed = true;
            self.settled();
            return;
        }
        if let Some(config) = self.tls.clone() {
            let fd = self.conns[idx].fd;
            match self.start_tls(fd, config) {
                Ok(conn) => {
                    if let Some(conn) = conn {
                        self.conns[idx].tls = Some(Box::new(conn));
                    } else {
                        self.conns[idx].ktls = true;
                    }
                }
                Err(error) => {
                    eprintln!("rt-bench: tls handshake failed: {error}");
                    self.fail();
                    self.conns[idx].closed = true;
                    self.settled();
                    return;
                }
            }
        }
        quickack(self.conns[idx].fd);
        self.arm_recv(idx);
        self.maybe_send(idx);
        self.settled();
    }

    /// Handshake, then either keep rustls (`Some`) or hand the keys to the
    /// kernel (`None`, meaning the caller switches to the plaintext arm).
    fn start_tls(
        &self,
        fd: RawFd,
        config: Arc<ClientConfig>,
    ) -> io::Result<Option<ClientConnection>> {
        let mut conn = crate::tls::connect(fd, config, &self.server_name)?;
        if !self.ktls {
            return Ok(Some(conn));
        }
        crate::tls::drain_tickets(&mut conn, fd)?;
        crate::tls::install_ktls(fd, conn)?;
        Ok(None)
    }

    /// One connection is out of the connection phase.
    fn settled(&mut self) {
        if self.pending == 0 {
            return;
        }
        self.pending -= 1;
        if self.pending == 0 {
            self.cfg.ready.fetch_add(1, Ordering::Release);
        }
    }











}

/// rustls writes records straight into the connection's transmit slot.
struct SlotWriter {
    base: *mut u8,
    offset: usize,
    cap: usize,
    len: usize,
}

mod on_recv;
