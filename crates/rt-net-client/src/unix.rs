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

use rt_ring::{BufRef, OpId, Reactor, RECVMSG_FD_CONTROL_LEN, RECVMSG_HEADER_LEN};

use crate::cancel::CancelToken;
use rt_net_common::arena::TxArena;
pub use rt_ring::net::UnixAddress;

const UNIX_TX_SLOT: usize = 65_536;
const UNIX_TX_COUNT: usize = 2;
pub const UNIX_RECV_SLOT: usize =
    65_536 + RECVMSG_HEADER_LEN as usize + RECVMSG_FD_CONTROL_LEN;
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

mod socket;
