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

mod udpsocket;
