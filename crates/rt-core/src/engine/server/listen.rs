use super::NetBind;
use std::io;
use std::net::TcpListener;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

/// The listening socket, TCP or Unix.
pub(crate) enum Listener {
    Tcp(TcpListener),
    Unix(UnixListener),
}

impl Listener {
    pub(crate) fn as_raw_fd(&self) -> RawFd {
        match self {
            Listener::Tcp(listener) => listener.as_raw_fd(),
            Listener::Unix(listener) => listener.as_raw_fd(),
        }
    }
}

/// Bind a listener (TCP or Unix). With `reuse_port`, the TCP listener is bound
/// with `SO_REUSEPORT` (via `rt-ring`) so a pool of runtimes can share it.
pub(crate) fn bind_listener(
    bind: NetBind,
    reuse_port: bool,
) -> io::Result<(Listener, u16, Option<PathBuf>)> {
    match bind {
        NetBind::Tcp(addr) => {
            let listener = if reuse_port {
                let fd = rt_ring::net::listen_reuseport(addr, 1024)?;
                // SAFETY: `fd` is a fresh, non-blocking listening socket we own;
                // `TcpListener` takes ownership and closes it on drop.
                unsafe { TcpListener::from_raw_fd(fd) }
            } else {
                TcpListener::bind(addr)?
            };
            let port = listener.local_addr()?.port();
            Ok((Listener::Tcp(listener), port, None))
        }
        NetBind::Unix(path) => {
            // A stale socket file would make `bind` fail with EADDRINUSE.
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path)?;
            Ok((Listener::Unix(listener), 0, Some(path)))
        }
    }
}

/// Disable Nagle on a connected socket. A response leaves the server as more
/// than one `send` (a head segment then a body segment), so with Nagle on the
/// second small write waits for the peer's delayed ACK — a ~40 ms stall per
/// request. Mature HTTP servers set this on every accepted connection.
pub(crate) fn set_nodelay(fd: RawFd) {
    let one: libc::c_int = 1;
    // SAFETY: `fd` is a live socket; the option value is a valid `c_int`.
    unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_NODELAY,
            (&one as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}
