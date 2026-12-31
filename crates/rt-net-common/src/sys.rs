//! Thin `libc` plumbing for the pieces io_uring does not create for us:
//! listening sockets, `connect` `sockaddr` bytes, and address lookups.
//!
//! Everything here is non-blocking except [`resolve_host`]: `getaddrinfo` may
//! hit the network, so callers run it off the reactor (`dns::resolve` uses a
//! blocking worker thread). The resulting fds are handed to `rt_ring` ops; this
//! module only builds sockets and converts addresses.

use std::ffi::{CStr, CString};
use std::io;
use std::mem::{size_of, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::os::unix::io::RawFd;
use std::path::Path;

/// Read a plain-old-data value as its raw byte representation.
///
/// # Safety
///
/// `T` must be `repr(C)`/POD with no padding-sensitive invariants; here it is
/// only ever called on `sockaddr*` structs, for which this is the kernel ABI.
unsafe fn as_bytes<T>(value: &T) -> &[u8] {
    std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>())
}

/// Close a descriptor, ignoring errors.
pub fn close(fd: RawFd) {
    unsafe {
        libc::close(fd);
    }
}

fn last_err() -> io::Error {
    io::Error::last_os_error()
}

/// A fresh non-blocking, close-on-exec TCP socket. Callers submit `Connect` (or
/// `Accept`, via a listener) through the ring.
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

/// Bind + listen a TCP listener with `SO_REUSEADDR`, optionally `SO_REUSEPORT`
/// (so several listeners can bind the same `addr:port` and share accepts across
/// threads — the scaling listener pool). Non-blocking and close-on-exec; the
/// ring's multishot `accept` owns it from here.
pub fn tcp_listen_opts(addr: SocketAddr, backlog: i32, reuse_port: bool) -> io::Result<RawFd> {
    let fd = tcp_socket(addr)?;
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
        // SAFETY: as above.
        let rc = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_REUSEPORT,
                (&one as *const libc::c_int).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        if rc < 0 {
            let e = last_err();
            close(fd);
            return Err(e);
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

/// Bind + listen a Unix-domain socket. Any stale socket file at `path` is
/// removed first (a bind would otherwise fail with `EADDRINUSE`).
pub fn unix_listen(path: &Path, backlog: i32) -> io::Result<RawFd> {
    let _ = std::fs::remove_file(path);
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(last_err());
    }
    let sa = unix_sockaddr(path)?;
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

/// Raw `sockaddr_un` bytes for `path`.
pub fn unix_sockaddr(path: &Path) -> io::Result<Vec<u8>> {
    let path_bytes = path.as_os_str().as_encoded_bytes();
    let mut sa: libc::sockaddr_un = unsafe { zeroed() };
    if path_bytes.len() + 1 > sa.sun_path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-net: unix socket path too long",
        ));
    }
    sa.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, b) in path_bytes.iter().enumerate() {
        sa.sun_path[i] = *b as libc::c_char;
    }
    let len = size_of::<libc::sa_family_t>() + path_bytes.len() + 1;
    // SAFETY: `sa` is fully initialized for the first `len` bytes.
    Ok(unsafe { as_bytes(&sa) }[..len].to_vec())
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
        .ok_or_else(|| io::Error::other("rt-net: unsupported address family"))
}

/// The peer address of a connected socket, when the family is IP.
pub fn peer_ip_addr(fd: RawFd) -> io::Result<Option<SocketAddr>> {
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let ptr = &mut storage as *mut libc::sockaddr_storage as *mut libc::sockaddr;
    if unsafe { libc::getpeername(fd, ptr, &mut len) } < 0 {
        return Err(last_err());
    }
    Ok(storage_to_socketaddr(&storage))
}

/// The peer address of a connected socket.
pub fn peer_addr(fd: RawFd) -> io::Result<SocketAddr> {
    peer_ip_addr(fd)?.ok_or_else(|| io::Error::other("rt-net: unsupported address family"))
}

/// Resolve `host` to its A/AAAA addresses via libc `getaddrinfo`.
///
/// This is the one blocking call in the module: `getaddrinfo` may consult
/// `nsswitch.conf` or the network. Callers keep it off the reactor.
pub fn resolve_host(host: &str) -> io::Result<Vec<IpAddr>> {
    let node = CString::new(host).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-net dns: host contains a NUL byte",
        )
    })?;
    let mut hints: libc::addrinfo = unsafe { zeroed() };
    hints.ai_family = libc::AF_UNSPEC;
    hints.ai_socktype = libc::SOCK_STREAM;
    let mut head: *mut libc::addrinfo = std::ptr::null_mut();
    // SAFETY: `node`/`hints` outlive the call; on success libc allocates the
    // list at `head`, which is freed exactly once below.
    let rc = unsafe { libc::getaddrinfo(node.as_ptr(), std::ptr::null(), &hints, &mut head) };
    if rc != 0 {
        return Err(io::Error::new(io::ErrorKind::NotFound, gai_message(rc)));
    }
    let ips = collect_ips(head);
    // SAFETY: `head` is the list libc allocated for this successful call.
    unsafe { libc::freeaddrinfo(head) };
    if ips.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "rt-net dns: no addresses for host",
        ));
    }
    Ok(ips)
}

fn collect_ips(head: *mut libc::addrinfo) -> Vec<IpAddr> {
    let mut out = Vec::new();
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: `cur` walks the list libc returned; every node is live.
        let node = unsafe { &*cur };
        if let Some(ip) = sockaddr_ip(node.ai_addr) {
            if !out.contains(&ip) {
                out.push(ip);
            }
        }
        cur = node.ai_next;
    }
    out
}

fn sockaddr_ip(sa: *const libc::sockaddr) -> Option<IpAddr> {
    if sa.is_null() {
        return None;
    }
    // SAFETY: `sa` is a live `sockaddr`; its family selects the concrete layout.
    unsafe {
        match (*sa).sa_family as libc::c_int {
            libc::AF_INET => {
                let sin = &*(sa as *const libc::sockaddr_in);
                Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(
                    sin.sin_addr.s_addr,
                ))))
            }
            libc::AF_INET6 => {
                let sin6 = &*(sa as *const libc::sockaddr_in6);
                Some(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)))
            }
            _ => None,
        }
    }
}

fn gai_message(code: libc::c_int) -> String {
    // SAFETY: `gai_strerror` returns a static, NUL-terminated string.
    let ptr = unsafe { libc::gai_strerror(code) };
    if ptr.is_null() {
        return format!("rt-net dns: getaddrinfo failed ({code})");
    }
    // SAFETY: `ptr` is a valid NUL-terminated C string.
    let message = unsafe { CStr::from_ptr(ptr) };
    format!("rt-net dns: {}", message.to_string_lossy())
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
