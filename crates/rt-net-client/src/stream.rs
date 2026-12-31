//! Raw stream listeners (Unix path/abstract and TCP) over the ring.
//!
//! Binding is a syscall; `accept` is a one-shot `Op::Accept` watched by the
//! reactor, yielding a connected [`UnixSocket`] (the same stream socket used by
//! `unix.connect`, now generic over the transport fd). An already-bound listener
//! descriptor can be adopted for socket activation.

use std::io;
use std::net::SocketAddr;
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::time::Instant;

use rt_ring::net::{
    bind_unix, listen_fd, unix_local_address, unix_socket, UnixAddress,
};
use rt_ring::{FdRef, Op, OpId, Reactor};

use crate::cancel::CancelToken;
use crate::fetch::cancel_and_reap;
use crate::fetch::transfer::await_op;
use crate::unix::{chmod_address, UnixSocket};

/// A listening stream socket, Unix or TCP.
pub struct StreamListener {
    reactor: Arc<Reactor>,
    fd: Option<OwnedFd>,
    local_tcp: Option<SocketAddr>,
    local_unix: Option<UnixAddress>,
    cancel: Arc<CancelToken>,
    accept_op: Option<OpId>,
}

impl StreamListener {
    /// Bind and listen on a TCP address.
    pub fn bind_tcp(
        reactor: Arc<Reactor>,
        addr: SocketAddr,
        backlog: i32,
        reuse_port: bool,
    ) -> io::Result<Self> {
        let raw = rt_net_common::sys::tcp_listen_opts(addr, backlog, reuse_port)?;
        // SAFETY: `tcp_listen_opts` returns a fresh owned fd.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let local = rt_net_common::sys::local_addr(fd.as_raw_fd())?;
        Ok(Self {
            reactor,
            fd: Some(fd),
            local_tcp: Some(local),
            local_unix: None,
            cancel: CancelToken::new(),
            accept_op: None,
        })
    }

    /// Bind and listen on a Unix path or abstract address.
    pub fn bind_unix(
        reactor: Arc<Reactor>,
        address: &UnixAddress,
        backlog: i32,
        mode: Option<u32>,
    ) -> io::Result<Self> {
        let raw = unix_socket()?;
        // SAFETY: `unix_socket` returns a fresh owned fd.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        bind_unix(fd.as_raw_fd(), address)?;
        if let Some(mode) = mode {
            chmod_address(address, mode)?;
        }
        listen_fd(fd.as_raw_fd(), backlog)?;
        Ok(Self {
            reactor,
            fd: Some(fd),
            local_tcp: None,
            local_unix: Some(address.clone()),
            cancel: CancelToken::new(),
            accept_op: None,
        })
    }

    /// Adopt an already-bound, listening descriptor (systemd socket activation).
    pub fn from_fd(reactor: Arc<Reactor>, fd: OwnedFd) -> io::Result<Self> {
        set_nonblocking(fd.as_raw_fd())?;
        let local_tcp = rt_net_common::sys::local_addr(fd.as_raw_fd()).ok();
        let local_unix = if local_tcp.is_some() {
            None
        } else {
            unix_local_address(fd.as_raw_fd()).ok()
        };
        Ok(Self {
            reactor,
            fd: Some(fd),
            local_tcp,
            local_unix,
            cancel: CancelToken::new(),
            accept_op: None,
        })
    }

    pub fn local_tcp_addr(&self) -> Option<SocketAddr> {
        self.local_tcp
    }

    pub fn unix_addr(&self) -> Option<&UnixAddress> {
        self.local_unix.as_ref()
    }

    pub fn raw_fd(&self) -> Option<RawFd> {
        self.fd.as_ref().map(|fd| fd.as_raw_fd())
    }

    pub fn cancel_token(&self) -> Arc<CancelToken> {
        Arc::clone(&self.cancel)
    }

    /// Accept one connection. With `nonblocking`, returns `Ok(None)` when no
    /// connection is pending; otherwise waits through the ring until `deadline`.
    pub async fn accept(
        &mut self,
        deadline: Option<Instant>,
        nonblocking: bool,
    ) -> io::Result<Option<UnixSocket>> {
        let fd = self
            .fd
            .as_ref()
            .map(|fd| fd.as_raw_fd())
            .ok_or_else(|| io::Error::other("rt-net stream: listener is closed"))?;
        if nonblocking {
            return try_accept(fd, Arc::clone(&self.reactor));
        }
        let op = self.reactor.submit_watched(Op::Accept {
            fd: FdRef::raw(fd),
            multishot: false,
            flags: (libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC) as i32,
        })?;
        self.accept_op = Some(op);
        self.cancel.track(Some(op));
        let result = await_op(&self.reactor, op, deadline.unwrap_or_else(forever)).await;
        if result.is_err() {
            cancel_and_reap(&self.reactor, op).await;
        }
        self.accept_op = None;
        self.cancel.track(None);
        let completion = result?;
        if completion.result < 0 {
            let code = -completion.result;
            if code == libc::EINTR || code == libc::ECANCELED {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "rt-net stream: accept cancelled",
                ));
            }
            return Err(io::Error::from_raw_os_error(code));
        }
        // SAFETY: a successful accept returned a fresh owned descriptor.
        let owned = unsafe { OwnedFd::from_raw_fd(completion.result) };
        UnixSocket::from_owned(Arc::clone(&self.reactor), owned).map(Some)
    }

    /// Cancel a pending accept and close the listener.
    pub async fn close(&mut self) {
        self.cancel.cancel();
        if let Some(op) = self.accept_op.take() {
            cancel_and_reap(&self.reactor, op).await;
        }
        self.cancel.track(None);
        self.fd = None;
    }
}

impl Drop for StreamListener {
    fn drop(&mut self) {
        if let Some(op) = self.accept_op.take() {
            self.reactor.unwatch_op(op);
            let _ = self.reactor.submit(Op::Cancel { target: op });
        }
    }
}

fn try_accept(fd: RawFd, reactor: Arc<Reactor>) -> io::Result<Option<UnixSocket>> {
    // SAFETY: `fd` is a live listener; the null name pointers are permitted.
    let raw = unsafe {
        libc::accept4(
            fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
        )
    };
    if raw < 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::WouldBlock {
            return Ok(None);
        }
        return Err(error);
    }
    // SAFETY: a successful accept4 returned a fresh owned descriptor.
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    UnixSocket::from_owned(reactor, owned).map(Some)
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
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

fn forever() -> Instant {
    Instant::now() + std::time::Duration::from_secs(60 * 60 * 24 * 365)
}
