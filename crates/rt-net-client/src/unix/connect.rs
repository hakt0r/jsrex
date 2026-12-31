use std::net::SocketAddr;
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::time::Instant;

use rt_net_common::sys;
use rt_ring::net::{unix_socket, UnixAddress};
use rt_ring::{Completion, FdRef, Op};

use crate::fetch::cancel_and_reap;
use crate::fetch::transfer::await_op;

use super::socket::{errno, forever};
use super::*;

impl UnixSocket {
    /// Connect a fresh Unix stream socket to a path or abstract address.
    pub async fn connect(reactor: Arc<Reactor>, address: &UnixAddress) -> io::Result<Self> {
        let raw = unix_socket()?;
        // SAFETY: `unix_socket` returns a fresh descriptor this function owns.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let addr = address.sockaddr()?;
        Self::connect_owned(reactor, fd, addr, None, None).await
    }

    /// Connect a fresh TCP stream socket to `addr`, bounded by `deadline`.
    pub async fn connect_tcp(
        reactor: Arc<Reactor>,
        addr: SocketAddr,
        deadline: Option<Instant>,
        cancel: Option<Arc<CancelToken>>,
    ) -> io::Result<Self> {
        let raw = sys::tcp_socket(addr)?;
        // SAFETY: `tcp_socket` returns a fresh descriptor this function owns.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        Self::connect_owned(reactor, fd, sys::tcp_sockaddr(addr), deadline, cancel).await
    }

    async fn connect_owned(
        reactor: Arc<Reactor>,
        fd: OwnedFd,
        addr: Vec<u8>,
        deadline: Option<Instant>,
        cancel: Option<Arc<CancelToken>>,
    ) -> io::Result<Self> {
        if cancel.as_ref().is_some_and(|token| token.is_cancelled()) {
            return Err(connect_cancelled());
        }
        let op = reactor.submit_watched(Op::Connect {
            fd: FdRef::raw(fd.as_raw_fd()),
            addr,
        })?;
        if let Some(token) = &cancel {
            token.track(Some(op));
        }
        let awaited = await_op(&reactor, op, deadline.unwrap_or_else(forever)).await;
        let cancelled = cancel.as_ref().is_some_and(|token| token.is_cancelled());
        if let Some(token) = &cancel {
            token.track(None);
        }
        let result = match awaited {
            Ok(completion) if !cancelled => check_connected(completion),
            other => {
                cancel_and_reap(&reactor, op).await;
                if cancelled {
                    Err(connect_cancelled())
                } else {
                    other.and_then(check_connected)
                }
            }
        };
        result?;
        Self::from_owned(reactor, fd)
    }
}

fn check_connected(completion: Completion) -> io::Result<()> {
    if completion.result < 0 {
        Err(errno(completion.result))
    } else {
        Ok(())
    }
}

fn connect_cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "rt-net tcp: connect cancelled")
}
