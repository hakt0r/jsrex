//! Thin `libc` plumbing for the pieces io_uring does not create for us:
//! listening sockets and `connect`/`peer` `sockaddr` bytes.
//!
//! Nothing here does I/O: the fds are handed to `rt-ring` ops. This mirrors
//! `rt_net`'s private module so `rt-http` can build TLS listeners/clients on the
//! same ring-native transport the plaintext path uses.

use std::io;
use std::mem::{size_of, zeroed};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::os::unix::io::RawFd;

/// Read a plain-old-data value as its raw byte representation.
///
/// # Safety
///
/// `T` must be `repr(C)`/POD; here it is only ever called on `sockaddr*` structs,
/// for which this is the kernel ABI.
unsafe fn as_bytes<T>(value: &T) -> &[u8] {
    std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>())
}

/// Disable Nagle on an accepted socket. Response records are written as a
/// unit; without this the second segment waits for a delayed ACK.
pub fn set_nodelay(fd: RawFd) {
    let one: libc::c_int = 1;
    // SAFETY: `fd` is a live socket and `one` is a valid `c_int` for the call.
    unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            libc::TCP_NODELAY,
            (&one as *const libc::c_int).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

/// Close a descriptor, ignoring errors.
pub fn close(fd: RawFd) {
    unsafe {
        libc::close(fd);
    }
}

/// Write `bytes` synchronously on a non-blocking socket, waiting briefly for
/// room. Used only on the server teardown path (the ring does all hot-path I/O).
pub fn send_all(fd: RawFd, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        // SAFETY: `bytes` is a live slice; `MSG_NOSIGNAL` suppresses SIGPIPE.
        let n = unsafe { libc::send(fd, bytes.as_ptr().cast(), bytes.len(), libc::MSG_NOSIGNAL) };
        if n > 0 {
            bytes = &bytes[n as usize..];
            continue;
        }
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "rt-http: socket closed",
            ));
        }
        let e = last_err();
        if e.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if e.kind() != io::ErrorKind::WouldBlock {
            return Err(e);
        }
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `pfd` is one valid `pollfd`; the timeout bounds teardown.
        let ready = unsafe { libc::poll(&mut pfd, 1, 100) };
        if ready < 0 && last_err().kind() != io::ErrorKind::Interrupted {
            return Err(last_err());
        }
    }
    Ok(())
}

fn last_err() -> io::Error {
    io::Error::last_os_error()
}

/// A fresh non-blocking, close-on-exec TCP listener bound to `addr` and
/// listening with `backlog`. The ring's multishot `accept` owns it from here.
pub fn tcp_listen(addr: SocketAddr, backlog: i32, reuse_port: bool) -> io::Result<RawFd> {
    let domain = if addr.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    };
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
    let one: libc::c_int = 1;
    // SAFETY: `fd` is a valid socket; `one` outlives the call.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            (&one as *const libc::c_int).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
    if reuse_port {
        // SAFETY: `fd` is a live socket; `one` outlives the call.
        unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_REUSEPORT,
                (&one as *const libc::c_int).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }
    let sa = tcp_sockaddr(addr);
    if unsafe { libc::bind(fd, sa.as_ptr().cast(), sa.len() as libc::socklen_t) } < 0 {
        let e = last_err();
        close(fd);
        return Err(e);
    }
    if unsafe { libc::listen(fd, backlog) } < 0 {
        let e = last_err();
        close(fd);
        return Err(e);
    }
    Ok(fd)
}

/// A fresh non-blocking, close-on-exec TCP socket for a client `connect`.
pub fn tcp_socket(addr: SocketAddr) -> io::Result<RawFd> {
    let domain = if addr.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    };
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
    Ok(fd)
}

/// The raw `sockaddr` bytes for a TCP address, as `connect`/`bind` expect.
pub fn tcp_sockaddr(addr: SocketAddr) -> Vec<u8> {
    match addr {
        SocketAddr::V4(v4) => {
            let sa = libc::sockaddr_in {
                sin_family: libc::AF_INET as libc::sa_family_t,
                sin_port: v4.port().to_be(),
                sin_addr: libc::in_addr {
                    s_addr: u32::from(*v4.ip()).to_be(),
                },
                sin_zero: [0; 8],
            };
            unsafe { as_bytes(&sa) }.to_vec()
        }
        SocketAddr::V6(v6) => {
            let sa = libc::sockaddr_in6 {
                sin6_family: libc::AF_INET6 as libc::sa_family_t,
                sin6_port: v6.port().to_be(),
                sin6_flowinfo: v6.flowinfo(),
                sin6_addr: libc::in6_addr {
                    s6_addr: v6.ip().octets(),
                },
                sin6_scope_id: v6.scope_id(),
            };
            unsafe { as_bytes(&sa) }.to_vec()
        }
    }
}

/// The local address bound to `fd` (resolves an ephemeral port `0`).
pub fn local_addr(fd: RawFd) -> io::Result<SocketAddr> {
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let ptr = &mut storage as *mut libc::sockaddr_storage as *mut libc::sockaddr;
    if unsafe { libc::getsockname(fd, ptr, &mut len) } < 0 {
        return Err(last_err());
    }
    storage_to_socketaddr(&storage)
        .ok_or_else(|| io::Error::other("rt-http: unsupported address family"))
}

/// The peer address of a connected socket, when the family is IP.
pub fn peer_addr(fd: RawFd) -> io::Result<SocketAddr> {
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let ptr = &mut storage as *mut libc::sockaddr_storage as *mut libc::sockaddr;
    if unsafe { libc::getpeername(fd, ptr, &mut len) } < 0 {
        return Err(last_err());
    }
    storage_to_socketaddr(&storage)
        .ok_or_else(|| io::Error::other("rt-http: unsupported address family"))
}

fn storage_to_socketaddr(storage: &libc::sockaddr_storage) -> Option<SocketAddr> {
    match storage.ss_family as libc::c_int {
        libc::AF_INET => {
            // SAFETY: family says this is a `sockaddr_in`.
            let sin =
                unsafe { &*(storage as *const libc::sockaddr_storage as *const libc::sockaddr_in) };
            let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
            Some(SocketAddr::V4(SocketAddrV4::new(
                ip,
                u16::from_be(sin.sin_port),
            )))
        }
        libc::AF_INET6 => {
            // SAFETY: family says this is a `sockaddr_in6`.
            let sin6 = unsafe {
                &*(storage as *const libc::sockaddr_storage as *const libc::sockaddr_in6)
            };
            let ip = Ipv6Addr::from(sin6.sin6_addr.s6_addr);
            Some(SocketAddr::V6(SocketAddrV6::new(
                ip,
                u16::from_be(sin6.sin6_port),
                sin6.sin6_flowinfo,
                sin6.sin6_scope_id,
            )))
        }
        _ => None,
    }
}
