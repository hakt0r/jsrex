//! Track B — the io_uring reactor.
//!
//! One ring per runtime thread. Completions never call into JS; the loop waits
//! for readiness, then reaps the whole completion queue in one batch and maps
//! it onto `rt_signals` updates.
//!
//! This crate is a **base layer**: it has no internal (`rt-*`) dependencies.
//!
//! # Zero-copy data path (ADR-0002)
//!
//! All kernel→user payloads land in **arenas**: page-aligned, page-registered
//! buffers with a stable base pointer that JS aliases once. A completion never
//! copies bytes out of the kernel; it yields a [`BufRef`] — `(arena, offset,
//! len)` — into the arena the caller registered.
//!
//! * **recv** comes from a ring-mapped provided buffer ring
//!   (`IORING_REGISTER_PBUF_RING`) with **multishot recv**
//!   (`IORING_RECV_MULTISHOT`), so one SQE services many packets with no copy
//!   and no per-op submission.
//! * **read** writes straight into an arena slot via **fixed buffers**
//!   (`IORING_REGISTER_BUFFERS` + `IORING_OP_READ_FIXED`).
//! * **write/send** read straight from an arena slot (`IORING_OP_WRITE_FIXED`,
//!   plain `IORING_OP_SEND` from the arena pointer).
//!
//! Consumed recv buffers are re-armed **only when the last [`BufRef`] to their
//! slot is released**, and re-arm is a pure memory write (one tail advance) —
//! no syscall. Release only records the freed slot; [`Reactor::reclaim`] (called
//! once per [`Reactor::drain`], and at the end of rt-core's tick) returns every
//! freed slot to the pool in **one pass**, never per buffer. [`Reactor::drain`]
//! never blocks and issues no syscall on the ring-mapped path;
//! [`Reactor::wait`] holds no lock while it awaits.

use std::os::unix::io::RawFd;

mod arena;
mod eval;
mod inner;
mod msg;
mod op;
mod parker;
mod pool;
mod reactor;
mod recv;
mod sqe;

/// Listening sockets (`SO_REUSEPORT` pools) and `SCM_RIGHTS` descriptor passing.
///
/// Engine-free kernel plumbing that sits beside the op set: a listener pool lets
/// N runtime threads accept on one `addr:port`, and fd passing moves a live
/// socket between threads/workers.
pub mod net;

pub use op::Op;
pub use reactor::Reactor;

/// Frozen op names owned by this crate (see `contracts.md` §2).
pub mod ops {
    pub const OP_OPENAT: &str = "op_ring_openat";
    pub const OP_READ: &str = "op_ring_read";
    pub const OP_WRITE: &str = "op_ring_write";
    pub const OP_STATX: &str = "op_ring_statx";
    /// Multishot.
    pub const OP_ACCEPT: &str = "op_ring_accept";
    pub const OP_RECV: &str = "op_ring_recv";
    pub const OP_SEND: &str = "op_ring_send";
    pub const OP_CONNECT: &str = "op_ring_connect";
    pub const OP_TIMEOUT: &str = "op_ring_timeout";
    pub const OP_CANCEL: &str = "op_ring_cancel";
    /// Generic fd readiness (io_uring `POLL_ADD`).
    pub const OP_WAIT_FD: &str = "op_ring_wait_fd";
    /// The once-per-tick entry point (the CQ drain).
    pub const OP_DRAIN: &str = "op_ring_drain";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_OPENAT, OP_READ, OP_WRITE, OP_STATX, OP_ACCEPT, OP_RECV, OP_SEND, OP_CONNECT,
        OP_TIMEOUT, OP_CANCEL, OP_WAIT_FD, OP_DRAIN,
    ];
}

/// Minimum kernel we support. Chosen from the opcodes actually used: multishot
/// `accept`, multishot `recv` and provided buffer rings want a 6.x LTS or
/// newer. Below this we fail with a clear message rather than a cryptic
/// `EINVAL`.
pub const MIN_KERNEL_MAJOR: u32 = 6;

/// Whether a kernel release is supported.
pub fn kernel_supported(major: u32) -> bool {
    major >= MIN_KERNEL_MAJOR
}

/// Whether a terminated multishot `accept` may be re-armed. A transient error
/// (a peer aborted between SYN and accept, a descriptor/memory shortage, or a
/// spurious wake) leaves the listen socket healthy; a fatal one (`EBADF`,
/// `EINVAL`, `ENOTSOCK`, …) means it can never accept again.
pub fn accept_retryable(result: i32) -> bool {
    matches!(
        -result,
        libc::ECONNABORTED
            | libc::EMFILE
            | libc::ENFILE
            | libc::ENOBUFS
            | libc::ENOMEM
            | libc::EAGAIN
            | libc::EINTR
    )
}

/// Buffer group id used for socket `Recv`.
pub const RECV_BUF_GROUP: u16 = 0;

/// Buffer group id used for socket `RecvMsg` (UDP). It draws from a dedicated
/// arena whose slots hold a full datagram, so a datagram larger than the TCP
/// recv slot survives instead of being truncated (CONTRACTS §7).
pub const UDP_RECV_BUF_GROUP: u16 = 1;

/// Buffer group id used for `RecvMsgFd` (stream sockets with `SCM_RIGHTS`).
pub const FD_RECV_BUF_GROUP: u16 = 2;

/// Bytes the kernel prepends to each multishot-`recvmsg` provided buffer
/// (`struct io_uring_recvmsg_out`).
pub const RECVMSG_HEADER_LEN: u32 = 16;

/// Name field reserved in each `recvmsg` buffer — `sizeof(struct sockaddr_storage)`,
/// enough for any IPv4 or IPv6 source address.
pub const RECVMSG_NAME_LEN: u32 = std::mem::size_of::<libc::sockaddr_storage>() as u32;

/// Maximum descriptors one `recvmsg` can carry (Linux `SCM_MAX_FD`). Reserving
/// the kernel's full limit means an incoming control message never truncates.
pub const MAX_PASSED_FDS: usize = 253;

/// `CMSG_SPACE(bytes)` for `bytes` of control payload.
pub(crate) const fn cmsg_space(bytes: usize) -> usize {
    let align = std::mem::size_of::<usize>();
    (std::mem::size_of::<libc::cmsghdr>() + bytes + align - 1) & !(align - 1)
}

/// Control field reserved in each `RecvMsgFd` buffer for `SCM_RIGHTS`.
pub const RECVMSG_FD_CONTROL_LEN: usize =
    cmsg_space(MAX_PASSED_FDS * std::mem::size_of::<RawFd>());

/// Size of `struct statx`; the kernel never writes more.
const STATX_BUF_LEN: usize = 0x100;

/// Slots in the internal arena used for `Statx` results. Sized for the bounded
/// request window (64) with headroom; an exhausted pool makes `rt-io` wait for a
/// slot instead of failing the stat.
const STATX_ARENA_SLOTS: usize = 256;

/// Identifies a registered arena.
pub type ArenaId = u32;

/// Arena ids at or above this are **external**: memory registered by a caller
/// (e.g. a JS `ArrayBuffer`/`SharedArrayBuffer` backing store), tracked for
/// [`BufRef`] resolution and `Send`/`Write` reads but **not owned** by the
/// reactor.
const EXTERNAL_BASE: ArenaId = 0x4000_0000;

/// A handle to a submitted operation.
pub type OpId = u64;

/// Unix peer credentials (`struct ucred`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ucred {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

/// A reference to `len` bytes at `offset` in arena `arena`. The kernel writes
/// directly into arenas; a [`BufRef`] is how those bytes are named without ever
/// being copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufRef {
    pub arena: ArenaId,
    pub offset: u32,
    pub len: u32,
}

/// One completed ring operation. `result` is the raw syscall return value
/// (negative errno on failure); `flags` are the raw CQE flags — see
/// [`io_uring::cqueue`].
///
/// Payloads are obtained as [`BufRef`]s via [`Reactor::take_refs`]. For socket
/// `Recv` the selected slot is also encoded in `flags` (decode with
/// [`io_uring::cqueue::buffer_select`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Completion {
    pub op: OpId,
    pub result: i32,
    pub flags: u32,
}

impl Completion {
    /// Whether a multishot op will keep producing completions (CQE `MORE`).
    /// A negative completion is terminal even if this were somehow set.
    pub fn more(&self) -> bool {
        self.result >= 0 && io_uring::cqueue::more(self.flags)
    }
}

/// A file descriptor reference: either a raw fd or an index into the
/// registered fixed-file table (see [`Reactor::register_files`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FdRef {
    /// A normal (unregistered) file descriptor.
    Raw(RawFd),
    /// An index into the fixed-file table installed with
    /// [`Reactor::register_files`].
    Fixed(u32),
}

impl FdRef {
    /// A raw file descriptor.
    pub const fn raw(fd: RawFd) -> Self {
        FdRef::Raw(fd)
    }

    /// An index into the fixed-file table.
    pub const fn fixed(idx: u32) -> Self {
        FdRef::Fixed(idx)
    }
}

impl From<RawFd> for FdRef {
    fn from(fd: RawFd) -> Self {
        FdRef::Raw(fd)
    }
}

#[cfg(test)]
mod tests;
