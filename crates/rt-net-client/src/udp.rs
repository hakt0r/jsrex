//! UDP over the ring: a first-class datagram socket.
//!
//! Bind is a syscall ([`rt_ring::net::udp_bind`]); data I/O goes through the ring.
//! `sendto` is `Op::SendTo` (a `sendmsg` reading straight from an arena slot) and
//! `recvmsg` is the multishot `Op::RecvMsg` over a **dedicated** provided-buffer
//! group sized for a full datagram, so an inbound datagram lands in an arena as a
//! [`BufRef`] with **no copy** and its source address is read back from the
//! reserved name field. The group is separate from the TCP recv pool so a slot
//! large enough for a 64 KiB datagram does not grow `RECV_SLOT × RECV_COUNT`.
//! Connecting a datagram socket is the ordinary `Op::Connect`.

use std::collections::VecDeque;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::net::{local_addr, recvmsg_source, sockaddr_bytes, udp_bind};
use rt_ring::{BufRef, FdRef, Op, OpId, Reactor, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN};

use crate::cancel::CancelToken;
use crate::fetch::cancel_and_reap;
use crate::fetch::transfer::await_op;
use rt_net_common::arena::TxArena;
use rt_net_common::handoff::UdpParts;

/// Largest UDP payload (an IPv6 datagram can carry 65527 bytes).
const UDP_TX_SLOT: usize = 65_536;
/// Transmit slots per socket (one in flight, one staging).
const UDP_TX_COUNT: usize = 2;
/// Receive slot: a full datagram plus the kernel's `recvmsg` header and source
/// name, which the kernel writes ahead of the payload in the same buffer.
const UDP_RECV_SLOT: usize = 65_536 + RECVMSG_HEADER_LEN as usize + RECVMSG_NAME_LEN as usize;
/// Dedicated receive slots (power of two): enough for many sockets awaiting a
/// datagram at once, at `UDP_RECV_SLOT` bytes each.
const UDP_RECV_COUNT: usize = 64;
/// How long a canceled receive may take to post its terminal completion.
const RETIRE_BUDGET: Duration = Duration::from_secs(1);
/// The re-check cadence for an owned receive. The op is in the reactor's watcher
/// set, so its completion may be routed to `retained` by any drain (the engine
/// tick, another op's waiter). `Reactor::wait` reports only fresh ring
/// completions, so a long deadline can sleep past one this socket must take
/// itself; re-check on the reactor's own slice. Measured idle cost of an armed
/// receive at this cadence: ~0.4% of one core.
const RECV_POLL: Duration = Duration::from_millis(2);

/// One received datagram: a zero-copy payload [`BufRef`] into the receive arena
/// and the address it came from.
pub struct Datagram {
    pub buf: BufRef,
    pub from: SocketAddr,
}

/// A bound UDP socket.
pub struct UdpSocket {
    reactor: Arc<Reactor>,
    fd: Option<OwnedFd>,
    tx: TxArena,
    local: SocketAddr,
    connected: bool,
    cancel: Arc<CancelToken>,
    /// The multishot receive owner of this socket. Its future may be dropped at
    /// any await (a `select!` arm that loses); the op then stays armed and
    /// watched, so the next `recv_from` adopts it instead of arming a second
    /// one. A descriptor may not be handed off while this is set.
    recv_op: Option<OpId>,
    /// A receive that already handed its datagram to a caller and is being
    /// canceled. It is settled before the next arm so two receives never race
    /// for the same datagram.
    retiring: Option<OpId>,
    /// Datagrams the ring delivered but no call has returned yet. A receive can
    /// complete more than one before its cancel lands; none may be dropped.
    inbound: VecDeque<Datagram>,
}

impl UdpSocket {
    /// Bind a UDP socket on `addr`, ensuring its dedicated receive group and
    /// registering its transmit arena.
    pub fn bind(reactor: Arc<Reactor>, addr: SocketAddr, reuse: bool) -> io::Result<Self> {
        let raw = udp_bind(addr, reuse)?;
        // SAFETY: `udp_bind` returns a fresh descriptor this function owns; no
        // other owner exists, so wrapping it in `OwnedFd` closes it exactly once.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let local = local_addr(fd.as_raw_fd())?;
        reactor.ensure_udp_recv_arena(UDP_RECV_SLOT, UDP_RECV_COUNT)?;
        let tx = TxArena::new(Arc::clone(&reactor), UDP_TX_SLOT, UDP_TX_COUNT)?;
        Ok(Self {
            reactor,
            fd: Some(fd),
            tx,
            local,
            connected: false,
            cancel: CancelToken::new(),
            recv_op: None,
            retiring: None,
            inbound: VecDeque::new(),
        })
    }

    /// Detach the reactor-independent parts for a handoff. The transmit arena is
    /// released here; the receiver allocates its own on its reactor. Refused
    /// while a receive is owned (armed or being retired): the new owner may not
    /// inherit a live op.
    pub fn into_parts(mut self) -> io::Result<UdpParts> {
        if self.recv_op.is_some() || self.retiring.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-net udp: socket has a receive in flight and cannot be handed off",
            ));
        }
        self.release_inbound();
        let fd = self
            .fd
            .take()
            .ok_or_else(|| io::Error::other("rt-net udp: socket was already handed off"))?;
        Ok(UdpParts::new(fd, self.local, self.connected))
    }

    /// Rebuild a socket from a handed-off descriptor on `reactor`, allocating
    /// the receive group and transmit arena exactly as [`bind`](Self::bind) does.
    pub fn from_parts(reactor: Arc<Reactor>, parts: UdpParts) -> io::Result<Self> {
        let local = parts.local_addr();
        let connected = parts.is_connected();
        reactor.ensure_udp_recv_arena(UDP_RECV_SLOT, UDP_RECV_COUNT)?;
        let tx = TxArena::new(Arc::clone(&reactor), UDP_TX_SLOT, UDP_TX_COUNT)?;
        Ok(Self {
            reactor,
            fd: Some(parts.into_fd()),
            tx,
            local,
            connected,
            cancel: CancelToken::new(),
            recv_op: None,
            retiring: None,
            inbound: VecDeque::new(),
        })
    }

    /// The local address, with an ephemeral port resolved.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// The shared cancellation handle for this socket's pending receive.
    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.cancel)
    }

    fn descriptor(&self) -> io::Result<RawFd> {
        self.fd
            .as_ref()
            .map(|fd| fd.as_raw_fd())
            .ok_or_else(|| io::Error::other("rt-net udp: socket was already handed off"))
    }

    /// Connect to `host:port`, resolving the hostname off the reactor.
    pub async fn connect_host(&mut self, host: &str, port: u16) -> io::Result<()> {
        let to = resolve_one(host, port).await?;
        self.connect(to).await
    }

    /// Send `data` to `host:port`, resolving the hostname off the reactor.
    pub async fn send_to_host(&mut self, data: &[u8], host: &str, port: u16) -> io::Result<usize> {
        let to = resolve_one(host, port).await?;
        self.send_to(data, to).await
    }

    /// Connect the socket so [`send`](Self::send) needs no destination.
    pub async fn connect(&mut self, to: SocketAddr) -> io::Result<()> {
        let op = self.reactor.submit(Op::Connect {
            fd: FdRef::raw(self.descriptor()?),
            addr: sockaddr_bytes(to),
        });
        let completion = self.finish(op).await?;
        if completion.result < 0 {
            return Err(errno(completion.result));
        }
        self.connected = true;
        Ok(())
    }

    /// Send `data` to `to`.
    pub async fn send_to(&mut self, data: &[u8], to: SocketAddr) -> io::Result<usize> {
        let fd = self.descriptor()?;
        let slot = self.stage(data)?;
        let buf = self.tx.buf_ref(slot, 0, data.len());
        let op = self.reactor.submit(Op::SendTo {
            fd: FdRef::raw(fd),
            buf,
            addr: sockaddr_bytes(to),
        });
        let result = self.finish(op).await;
        self.tx.free(slot);
        finish_sent(result)
    }

    /// Send `data` on a connected socket.
    pub async fn send(&mut self, data: &[u8]) -> io::Result<usize> {
        if !self.connected {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "rt-net udp: socket is not connected; use send_to or connect first",
            ));
        }
        let fd = self.descriptor()?;
        let slot = self.stage(data)?;
        let buf = self.tx.buf_ref(slot, 0, data.len());
        let op = self.reactor.submit(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        });
        let result = self.finish(op).await;
        self.tx.free(slot);
        finish_sent(result)
    }

    /// Receive one datagram and its source address.
    ///
    /// **Cancel-safe.** Dropping this future must never abandon a multishot
    /// `RecvMsg`: an abandoned op stays armed in io_uring, keeps consuming the
    /// shared provided-buffer group, and steals datagrams from every later
    /// receive on the same fd. So the op is owned by the socket, not by the call:
    /// a future dropped at an await leaves it armed and watched, and the next
    /// call adopts it. The op is cancelled only after its datagram has been
    /// returned, and its terminal completion is settled before another arm.
    pub async fn recv_from(&mut self) -> io::Result<Datagram> {
        if let Some(datagram) = self.inbound.pop_front() {
            return Ok(datagram);
        }
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "rt-net udp: socket was closed",
            ));
        }
        self.finish_retiring().await?;
        let mut scratch: Vec<rt_ring::Completion> = Vec::new();
        loop {
            if let Some(datagram) = self.inbound.pop_front() {
                return Ok(datagram);
            }
            let op = match self.recv_op {
                Some(op) => op,
                None => self.arm()?,
            };
            let (terminal, failure) = self.drain_recv(op);
            if terminal {
                self.retire_terminal(op);
            }
            if let Some(datagram) = self.inbound.pop_front() {
                if !terminal {
                    self.retire(op);
                    self.finish_retiring().await?;
                }
                return Ok(datagram);
            }
            if let Some(result) = failure {
                return Err(errno(result));
            }
            if terminal {
                continue;
            }
            self.reactor.wait(RECV_POLL).await?;
            self.reactor.drain_fresh(&mut scratch);
            self.reactor.defer(std::mem::take(&mut scratch));
        }
    }

    /// Cancel every receive and wait for it to settle, then close the
    /// descriptor. Returns only when no op names this fd.
    pub async fn close(&mut self) {
        self.cancel.cancel();
        if let Some(op) = self.recv_op.take() {
            cancel_and_reap(&self.reactor, op).await;
        }
        if let Some(op) = self.retiring.take() {
            cancel_and_reap(&self.reactor, op).await;
        }
        self.release_inbound();
        self.fd = None;
    }

    /// Arm the socket's receive op, unless a dropped call already left one.
    fn arm(&mut self) -> io::Result<OpId> {
        let op = self.reactor.submit_watched(Op::RecvMsg {
            fd: FdRef::raw(self.descriptor()?),
        })?;
        self.recv_op = Some(op);
        self.cancel.track(Some(op));
        Ok(op)
    }

    /// Take everything `op` has delivered so far, queueing each datagram. Returns
    /// whether the multishot op ended and, if it did, its terminal result.
    fn drain_recv(&mut self, op: OpId) -> (bool, Option<i32>) {
        let mut terminal = false;
        let mut failure = None;
        while let Some(completion) = self.reactor.take_completion(op) {
            terminal |= !completion.more();
            if completion.result < 0 {
                failure = Some(completion.result);
            }
        }
        for buf in self.reactor.take_refs(op) {
            let from =
                recvmsg_source(self.reactor.arena(buf.arena), buf).unwrap_or_else(unspecified);
            self.inbound.push_back(Datagram { buf, from });
        }
        (terminal, failure)
    }

    /// Cancel the receive whose datagram was just returned. It stays watched
    /// until [`finish_retiring`](Self::finish_retiring) so a straggler completes
    /// into its own buffer instead of being dropped.
    fn retire(&mut self, op: OpId) {
        self.recv_op = None;
        self.retiring = Some(op);
        let _ = self.reactor.submit(Op::Cancel { target: op });
    }

    /// The op ended on its own; no cancel is needed.
    fn retire_terminal(&mut self, op: OpId) {
        self.recv_op = None;
        self.cancel.track(None);
        self.reactor.unwatch_op(op);
    }

    /// Settle a canceled receive before the socket arms another. Any datagram it
    /// delivered meanwhile is kept, not released: a cancel races the kernel and
    /// dropping that completion would lose a datagram the peer already sent.
    async fn finish_retiring(&mut self) -> io::Result<()> {
        let Some(op) = self.retiring else {
            return Ok(());
        };
        let mut scratch: Vec<rt_ring::Completion> = Vec::new();
        let deadline = Instant::now() + RETIRE_BUDGET;
        let mut result = Ok(());
        loop {
            let (terminal, _) = self.drain_recv(op);
            if terminal || Instant::now() >= deadline {
                break;
            }
            if let Err(error) = self.reactor.wait(RECV_POLL).await {
                result = Err(error);
                break;
            }
            self.reactor.drain_fresh(&mut scratch);
            self.reactor.defer(std::mem::take(&mut scratch));
        }
        self.reactor.unwatch_op(op);
        self.retiring = None;
        self.cancel.track(None);
        result
    }

    fn release_inbound(&mut self) {
        while let Some(datagram) = self.inbound.pop_front() {
            self.reactor.release(datagram.buf);
        }
    }

    /// Copy `data` into a transmit slot.
    fn stage(&mut self, data: &[u8]) -> io::Result<u32> {
        if data.len() > self.tx.slot_size() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt-net udp: datagram exceeds the transmit slot",
            ));
        }
        let slot = self.tx.alloc().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-net udp: transmit arena exhausted",
            )
        })?;
        let off = self.tx.slot_offset(slot);
        self.tx.slice_mut(off, data.len()).copy_from_slice(data);
        Ok(slot)
    }

    async fn finish(&self, op: io::Result<OpId>) -> io::Result<rt_ring::Completion> {
        let op = op?;
        await_op(&self.reactor, op, forever()).await
    }
}

impl Drop for UdpSocket {
    fn drop(&mut self) {
        for op in [self.recv_op.take(), self.retiring.take()]
            .into_iter()
            .flatten()
        {
            self.reactor.unwatch_op(op);
            let _ = self.reactor.submit(Op::Cancel { target: op });
        }
        self.release_inbound();
    }
}

fn finish_sent(completion: io::Result<rt_ring::Completion>) -> io::Result<usize> {
    let completion = completion?;
    if completion.result < 0 {
        return Err(errno(completion.result));
    }
    Ok(completion.result as usize)
}

async fn resolve_one(host: &str, port: u16) -> io::Result<SocketAddr> {
    crate::dns::resolve(host, port)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "rt-net udp: no addresses for host"))
}

/// A datagram socket has no natural time limit; this is effectively unbounded.
fn forever() -> Instant {
    Instant::now() + Duration::from_secs(60 * 60 * 24 * 365)
}

fn errno(result: i32) -> io::Error {
    io::Error::from_raw_os_error(-result)
}

fn unspecified() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
}
