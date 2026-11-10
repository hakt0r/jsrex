use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd, RawFd};

use super::{last_err, local_addr, setsockopt_on, sockaddr_bytes};

/// Create a TCP listener with `SO_REUSEADDR | SO_REUSEPORT`, bound to `addr` and
/// listening with `backlog`. Non-blocking and close-on-exec.
///
/// `SO_REUSEPORT` lets several threads/processes each bind the *same* `addr:port`
/// and have the kernel load-balance incoming connections across the group — the
/// basis of the listener pool.
pub fn listen_reuseport(addr: SocketAddr, backlog: i32) -> io::Result<RawFd> {
    let domain = if addr.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    };
    // SAFETY: a plain `socket(2)`.
    let fd = unsafe {
        libc::socket(
            domain,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(last_err());
    }
    if let Err(e) = setsockopt_on(fd, libc::SOL_SOCKET, libc::SO_REUSEADDR)
        .and_then(|()| setsockopt_on(fd, libc::SOL_SOCKET, libc::SO_REUSEPORT))
    {
        // SAFETY: `fd` is valid and owned here.
        unsafe { libc::close(fd) };
        return Err(e);
    }
    let sa = sockaddr_bytes(addr);
    // SAFETY: `fd` is valid and `sa` is a well-formed `sockaddr`.
    if unsafe { libc::bind(fd, sa.as_ptr().cast(), sa.len() as libc::socklen_t) } < 0 {
        let e = last_err();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    if unsafe { libc::listen(fd, backlog) } < 0 {
        let e = last_err();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    Ok(fd)
}

/// A group of `SO_REUSEPORT` listeners bound to one `addr:port`.
///
/// Bind one pool per runtime thread/worker; register each fd with that thread's
/// reactor and accept on it. The kernel spreads new connections across the pool,
/// so a single `accept` fan-out costs nothing in user space.
#[derive(Debug)]
pub struct ListenerPool {
    listeners: Vec<OwnedFd>,
    local: SocketAddr,
}

impl ListenerPool {
    /// Bind `count` listeners on `addr`. With an ephemeral port (`port == 0`) the
    /// first bind chooses the port and the rest reuse it.
    pub fn bind(addr: SocketAddr, count: usize, backlog: i32) -> io::Result<Self> {
        assert!(count > 0, "ListenerPool needs at least one listener");
        let first = listen_reuseport(addr, backlog)?;
        let local = local_addr(first)?;
        // SAFETY: `first` is a fresh fd we own.
        let mut listeners = vec![unsafe { OwnedFd::from_raw_fd(first) }];
        for _ in 1..count {
            let fd = listen_reuseport(local, backlog)?;
            // SAFETY: `fd` is a fresh fd we own.
            listeners.push(unsafe { OwnedFd::from_raw_fd(fd) });
        }
        Ok(Self { listeners, local })
    }

    /// Bind `count` listeners on `127.0.0.1:0`.
    pub fn bind_ephemeral(count: usize, backlog: i32) -> io::Result<Self> {
        Self::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), count, backlog)
    }

    /// The shared local address.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    pub fn len(&self) -> usize {
        self.listeners.len()
    }

    pub fn is_empty(&self) -> bool {
        self.listeners.is_empty()
    }

    /// The raw fd of listener `i`, or `None` if out of range. The pool keeps
    /// ownership; the fd stays valid until the pool drops.
    pub fn get(&self, i: usize) -> Option<RawFd> {
        self.listeners.get(i).map(|l| l.as_raw_fd())
    }

    /// Every raw fd, in order.
    pub fn fds(&self) -> impl Iterator<Item = RawFd> + '_ {
        self.listeners.iter().map(|l| l.as_raw_fd())
    }

    /// Take listener `i` out of the pool as an owned fd (for a runtime thread to
    /// register with its reactor).
    pub fn take(&mut self, i: usize) -> Option<OwnedFd> {
        if i < self.listeners.len() {
            Some(self.listeners.swap_remove(i))
        } else {
            None
        }
    }

    /// Take every listener, consuming the pool.
    pub fn into_fds(self) -> Vec<OwnedFd> {
        self.listeners
    }
}
