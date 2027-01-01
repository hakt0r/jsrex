//! Unix stream sockets over the ring, with `SCM_RIGHTS` descriptor passing.
//!
//! Connecting is [`rt_ring::net::UnixAddress`] + `Op::Connect`; data I/O is
//! `Op::SendMsgFd` and the multishot `Op::RecvMsgFd` over a dedicated
//! provided-buffer group. Both directions hand descriptors to and from the
//! caller as `RawFd` / `OwnedFd`; the kernel transport stays in the reactor.

use std::collections::VecDeque;
use std::io;
use std::os::unix::io::{OwnedFd, RawFd};
use std::sync::Arc;
use std::time::Duration;

use rt_ring::{BufRef, OpId, Reactor, RECVMSG_FD_CONTROL_LEN, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN};

use crate::cancel::CancelToken;
use rt_net_common::arena::TxArena;
pub use rt_ring::net::{UnixAddress, Ucred};

/// Set or clear `TCP_NODELAY` on any connected stream socket.
pub fn set_nodelay(fd: RawFd, enable: bool) -> io::Result<()> {
    rt_ring::net::set_nodelay(fd, enable)
}

/// The credentials of a connected Unix socket's peer (`SO_PEERCRED`).
pub fn peer_cred(fd: RawFd) -> io::Result<Ucred> {
    rt_ring::net::peer_cred(fd)
}

pub(crate) enum UnixPeek {
    Empty,
    Eof,
    Data,
}

/// Peek at a non-blocking Unix socket without consuming queued data or arming
/// a reactor receive, so raw-fd polling remains authoritative.
pub(crate) fn peek_unix(fd: RawFd, eof_on_zero: bool) -> io::Result<UnixPeek> {
    let mut byte = [0u8; 1];
    loop {
        // SAFETY: `byte` is a valid 1-byte writable buffer and `fd` is live.
        let n = unsafe {
            libc::recv(
                fd,
                byte.as_mut_ptr().cast::<libc::c_void>(),
                byte.len(),
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        };
        if n > 0 {
            return Ok(UnixPeek::Data);
        }
        if n == 0 {
            return Ok(if eof_on_zero {
                UnixPeek::Eof
            } else {
                UnixPeek::Data
            });
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(UnixPeek::Empty),
            _ => return Err(error),
        }
    }
}

/// Make a descriptor non-blocking.
pub(crate) fn ensure_nonblocking(fd: RawFd) -> io::Result<()> {
    // SAFETY: `fd` is alive; `F_GETFL`/`F_SETFL` take no pointers.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if flags & libc::O_NONBLOCK == 0 {
        // SAFETY: as above.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Apply `mode` to a Unix socket path after binding.
pub(crate) fn chmod_address(address: &UnixAddress, mode: u32) -> io::Result<()> {
    let UnixAddress::Path(path) = address else {
        return Ok(());
    };
    let cpath = std::ffi::CString::new(path.as_bytes()).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidInput, "unix socket path contains NUL")
    })?;
    // SAFETY: `cpath` is a NUL-terminated path valid for the call.
    if unsafe { libc::chmod(cpath.as_ptr(), mode as libc::mode_t) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

const UNIX_TX_SLOT: usize = 65_536;
const UNIX_TX_COUNT: usize = 2;
pub const UNIX_RECV_SLOT: usize =
    65_536
        + RECVMSG_HEADER_LEN as usize
        + RECVMSG_NAME_LEN as usize
        + RECVMSG_FD_CONTROL_LEN;
const UNIX_RECV_COUNT: usize = 32;
const RECV_POLL: Duration = Duration::from_millis(2);
const RETIRE_BUDGET: Duration = Duration::from_secs(1);

/// One `recvmsg` result: a zero-copy payload [`BufRef`] and the descriptors
/// attached to it. Both are owned by the caller; the payload is released with
/// [`Reactor::release`] and the descriptors close on drop.
#[derive(Debug)]
pub struct UnixMessage {
    pub data: BufRef,
    pub fds: Vec<OwnedFd>,
}

/// A connected Unix stream socket driven by the reactor.
pub struct UnixSocket {
    reactor: Arc<Reactor>,
    fd: Option<OwnedFd>,
    tx: TxArena,
    cancel: Arc<CancelToken>,
    recv_op: Option<OpId>,
    retiring: Option<OpId>,
    inbound: VecDeque<UnixMessage>,
    eof: bool,
}

/// Close a descriptor received from `recvmsg` (or any raw fd the surface owns).
pub fn close_fd(fd: RawFd) -> io::Result<()> {
    if fd < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-net unix: invalid descriptor",
        ));
    }
    // SAFETY: `fd` is a non-negative descriptor the caller owns.
    if unsafe { libc::close(fd) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

mod connect;
mod dgram;
mod socket;
mod socket_tx;

pub use dgram::{UnixDatagram, UnixDatagramMessage};
