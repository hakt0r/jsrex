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

struct Conn {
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

    fn on_recv(&mut self, idx: usize, cmp: Completion) {
        if cmp.result < 0 {
            // The multishot recv terminated; a new op replaces this one.
            self.conns[idx].recv_op = None;
            self.ops.remove(&cmp.op);
            if std::env::var_os("LG_DEBUG").is_some() {
                eprintln!("rt-bench: conn {idx} recv error {}", cmp.result);
            }
            if cmp.result == -ENOBUFS {
                self.arm_recv(idx);
            } else {
                self.fail();
                self.conns[idx].closed = true;
            }
            return;
        }
        if cmp.result == 0 {
            // EOF: the peer closed; the recv op is finished.
            self.conns[idx].recv_op = None;
            self.ops.remove(&cmp.op);
            self.conns[idx].closed = true;
            return;
        }
        quickack(self.conns[idx].fd);
        let got = if self.conns[idx].ktls {
            self.count_slot(idx, cmp.result as usize)
        } else if self.conns[idx].tls.is_some() {
            self.count_tls(idx, cmp.op)
        } else {
            self.count_refs(idx, cmp.op)
        };
        if self.conns[idx].ktls {
            self.conns[idx].recv_op = None;
            self.ops.remove(&cmp.op);
            self.arm_recv(idx);
        }
        if got > 0 {
            self.conns[idx].answered += got;
            self.cfg.reqs.fetch_add(got, Ordering::Relaxed);
            self.record_latency(idx);
            self.maybe_send(idx);
        }
    }

    /// kTLS delivers plaintext into the connection's fixed receive slot.
    fn count_slot(&mut self, idx: usize, len: usize) -> u64 {
        let base = self.conns[idx].rx_slot as usize * RX_SLOT;
        let arena = self.reactor.arena(self.rx);
        let end = (base + len).min(arena.len());
        if end <= base {
            return 0;
        }
        let bytes = &arena[base..end];
        scan_into(&mut self.conns[idx], bytes)
    }

    /// Ciphertext from a multishot read, decrypted by this connection's rustls.
    fn count_tls(&mut self, idx: usize, op: OpId) -> u64 {
        let mut refs = std::mem::take(&mut self.refs);
        refs.clear();
        self.reactor.take_refs_into(op, &mut refs);
        let mut got = 0u64;
        let mut broken = false;
        let mut chunks = std::mem::take(&mut self.plain_scratch);
        chunks.clear();
        for r in refs.drain(..) {
            let arena = self.reactor.arena(r.arena);
            let a = r.offset as usize;
            let b = a + r.len as usize;
            if b <= arena.len() {
                let bytes = &arena[a..b];
                let mut reader = bytes;
                if let Some(conn) = self.conns[idx].tls.as_deref_mut() {
                    while !reader.is_empty() {
                        match conn.read_tls(&mut reader) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(_) => {
                                broken = true;
                                break;
                            }
                        }
                        if conn.process_new_packets().is_err() {
                            broken = true;
                            break;
                        }
                    }
                    let mut buf = [0u8; 4_096];
                    while let Ok(n) = conn.reader().read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        chunks.extend_from_slice(&buf[..n]);
                    }
                }
            }
            self.reactor.release(r);
        }
        self.refs = refs;
        if broken {
            self.conns[idx].closed = true;
        }
        if !chunks.is_empty() {
            got += scan_into(&mut self.conns[idx], &chunks);
        }
        self.plain_scratch = chunks;
        got
    }

    fn count_refs(&mut self, idx: usize, op: OpId) -> u64 {
        let mut refs = std::mem::take(&mut self.refs);
        refs.clear();
        self.reactor.take_refs_into(op, &mut refs);
        let mut got = 0u64;
        for r in refs.drain(..) {
            let arena = self.reactor.arena(r.arena);
            let a = r.offset as usize;
            let b = a + r.len as usize;
            if b <= arena.len() {
                got += scan_into(&mut self.conns[idx], &arena[a..b]);
            }
            self.reactor.release(r);
        }
        self.refs = refs;
        got
    }

    fn arm_recv(&mut self, idx: usize) {
        let fd = self.conns[idx].fd;
        let op = if self.conns[idx].ktls {
            let buf = BufRef {
                arena: self.rx,
                offset: self.conns[idx].rx_slot * RX_SLOT as u32,
                len: RX_SLOT as u32,
            };
            self.reactor.submit_batched(Op::RecvOne {
                fd: FdRef::raw(fd),
                buf,
            })
        } else {
            self.reactor.submit_batched(Op::Recv { fd: FdRef::raw(fd) })
        };
        match op {
            Ok(op) => {
                self.conns[idx].recv_op = Some(op);
                self.ops.insert(op, idx);
            }
            Err(_) => {
                if std::env::var_os("LG_DEBUG").is_some() {
                    eprintln!("rt-bench: conn {idx} arm_recv failed");
                }
                self.fail();
                self.conns[idx].closed = true;
            }
        }
    }

    /// Keep `depth` requests in flight: write the missing ones into this
    /// connection's transmit slot and submit one `Send` for the batch.
    fn maybe_send(&mut self, idx: usize) {
        if self.conns[idx].closed || self.conns[idx].send_op.is_some() {
            return;
        }
        let outstanding = self.conns[idx].produced - self.conns[idx].answered;
        let max_want = if self.request.len() > TLS_CHUNK {
            1
        } else {
            self.tx_slot_size / self.request.len()
        };
        let want = (self.depth.saturating_sub(outstanding) as usize).min(max_want);
        if want == 0 {
            return;
        }
        let slot = self.conns[idx].tx_slot as usize;
        let req = self.request.len();
        let len = if let Some(conn) = self.conns[idx].tls.as_deref_mut() {
            let mut writer = SlotWriter {
                base: self.tx_base,
                offset: slot * self.tx_slot_size,
                cap: self.tx_slot_size,
                len: 0,
            };
            let mut written = 0usize;
            let mut off = 0usize;
            let total = want * req;
            while written < total {
                let take = (total - written).min(TLS_CHUNK).min(req - off);
                if let Err(error) = conn.writer().write_all(&self.request[off..off + take]) {
                    if std::env::var_os("LG_DEBUG").is_some() {
                        eprintln!("rt-bench: conn {idx} writer failed: {error}");
                    }
                    self.fail();
                    self.conns[idx].closed = true;
                    return;
                }
                off += take;
                if off == req {
                    off = 0;
                }
                written += take;
                while conn.wants_write() {
                    if let Err(error) = conn.write_tls(&mut writer) {
                        if std::env::var_os("LG_DEBUG").is_some() {
                            eprintln!(
                                "rt-bench: conn {idx} write_tls failed: {error} (len={})",
                                writer.len
                            );
                        }
                        self.fail();
                        self.conns[idx].closed = true;
                        return;
                    }
                }
            }
            writer.len
        } else {
            // SAFETY: this slot is exclusively this connection's and no send
            // reading it is in flight (checked above); `tx_mem` is sized
            // `count * tx_slot_size`.
            unsafe {
                let dst = self.tx_base.add(slot * self.tx_slot_size);
                for k in 0..want {
                    std::ptr::copy_nonoverlapping(self.request.as_ptr(), dst.add(k * req), req);
                }
            }
            want * req
        };
        if len == 0 {
            return;
        }
        self.conns[idx].send_len = len;
        self.conns[idx].sent = 0;
        let fd = self.conns[idx].fd;
        // The ref names the external arena; `offset` is added to its base, so the
        // per-connection slot offset is encoded here.
        let buf = BufRef {
            arena: self.tx,
            offset: (slot * self.tx_slot_size) as u32,
            len: len as u32,
        };
        let op = self.reactor.submit_batched(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        });
        self.conns[idx].produced += want as u64;
        if self.depth == 1 {
            self.conns[idx].sent_at = Some(Instant::now());
        }
        self.track_send(idx, op);
    }

    /// A short write: submit what the kernel has not taken yet.
    fn submit_remainder(&mut self, idx: usize) {
        let slot = self.conns[idx].tx_slot as usize;
        let sent = self.conns[idx].sent;
        let remaining = self.conns[idx].send_len - sent;
        let fd = self.conns[idx].fd;
        let buf = BufRef {
            arena: self.tx,
            offset: (slot * self.tx_slot_size + sent) as u32,
            len: remaining as u32,
        };
        let op = self.reactor.submit_batched(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        });
        self.track_send(idx, op);
    }

    /// A serial (depth 1) connection has exactly one request outstanding, so the
    /// send's timestamp is its round-trip start. Pipelined runs report no
    /// percentiles: a completion cannot be attributed to one request.
    fn record_latency(&mut self, idx: usize) {
        let Some(started) = self.conns[idx].sent_at.take() else {
            return;
        };
        let micros = started.elapsed().as_micros() as usize;
        self.lat_max = self.lat_max.max(micros as u64);
        let bucket = micros.min(LAT_BUCKETS - 1);
        self.lat[bucket] = self.lat[bucket].saturating_add(1);
    }

    fn track(&mut self, idx: usize, op: io::Result<OpId>) {
        match op {
            Ok(op) => {
                self.ops.insert(op, idx);
            }
            Err(e) => {
                eprintln!("rt-bench: submit failed: {e}");
                self.fail();
                self.conns[idx].closed = true;
                self.settled();
            }
        }
    }

    fn track_send(&mut self, idx: usize, op: io::Result<OpId>) {
        match op {
            Ok(op) => {
                self.conns[idx].send_op = Some(op);
                self.ops.insert(op, idx);
            }
            Err(e) => {
                eprintln!("rt-bench: send submit failed: {e}");
                self.fail();
                self.conns[idx].closed = true;
            }
        }
    }

    fn fail(&self) {
        self.cfg.errs.fetch_add(1, Ordering::Relaxed);
    }
}

/// rustls writes records straight into the connection's transmit slot.
struct SlotWriter {
    base: *mut u8,
    offset: usize,
    cap: usize,
    len: usize,
}

impl Write for SlotWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let room = self.cap.saturating_sub(self.len);
        let n = room.min(buf.len());
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "rt-bench: tx slot full",
            ));
        }
        // SAFETY: `offset + len + n` stays inside this connection's slot, which
        // no `Send` is reading (the caller checked `send_op` is clear).
        unsafe {
            std::ptr::copy_nonoverlapping(buf.as_ptr(), self.base.add(self.offset + self.len), n);
        }
        self.len += n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Parse whole responses out of `bytes`, stitching across buffers when needed.
fn scan_into(c: &mut Conn, bytes: &[u8]) -> u64 {
    if c.leftover.is_empty() {
        let (n, used) = scan(bytes);
        if used < bytes.len() {
            c.leftover.extend_from_slice(&bytes[used..]);
        }
        n
    } else {
        c.leftover.extend_from_slice(bytes);
        let (n, used) = scan(&c.leftover);
        if used > 0 {
            c.leftover.drain(..used);
        }
        n
    }
}
