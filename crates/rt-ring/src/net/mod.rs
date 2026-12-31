//! Listening sockets and descriptor passing — kernel plumbing the op set does
//! not cover.
//!
//! Two primitives live here, both engine-free and testable on their own:
//!
//! * [`listen_reuseport`] / [`ListenerPool`] — an `SO_REUSEPORT` listener, and a
//!   group of them bound to the same `addr:port` so the kernel load-balances
//!   incoming connects across runtime threads/workers.
//! * [`socketpair`] / [`send_fd`] / [`recv_fd`] — pass a live file descriptor
//!   (an accepted TCP/UDP socket, a TLS-wrapped stream, a file) between threads
//!   or processes over an `AF_UNIX` socketpair using `SCM_RIGHTS`.
//!
//! Nothing here blocks the reactor: sockets are `O_NONBLOCK | O_CLOEXEC`, and
//! [`recv_fd`] returns `Ok(None)` when there is nothing to receive yet, so a tick
//! can poll it without stalling.

mod fdpass;
mod listen;
mod unix;

/// Named socket-handoff channels.
///
/// A channel is a `socketpair(AF_UNIX)` held in a **process-global** registry by
/// name. The parent side sends a live connection's fd on it with
/// [`send`](handoff::send) (SCM_RIGHTS); a worker in the same process resolves the
/// same name and [`recv`](handoff::recv)s the fd. Because workers are OS threads
/// in one process, one registry serves both ends; `SCM_RIGHTS` is used for the
/// transfer regardless (it is the mechanism that also works across a real
/// `fork`/`exec` boundary).
pub mod handoff;

pub use fdpass::{into_raw, raw, recv_fd, send_fd, socketpair};
pub use listen::{listen_reuseport, ListenerPool};
pub use unix::{
    bind_unix, listen_fd, set_pass_cred, unix_datagram_socket, unix_local_address, unix_socket,
    UnixAddress,
};
pub use crate::Ucred;

use std::io;
use std::mem::{size_of, zeroed};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::os::unix::io::RawFd;

use crate::{BufRef, RECVMSG_FD_CONTROL_LEN, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN};

/// The local address bound to `fd` (resolves an ephemeral port `0`).
pub fn local_addr(fd: RawFd) -> io::Result<SocketAddr> {
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let ptr = &mut storage as *mut libc::sockaddr_storage as *mut libc::sockaddr;
    if unsafe { libc::getsockname(fd, ptr, &mut len) } < 0 {
        return Err(last_err());
    }
    storage_to_socketaddr(&storage)
        .ok_or_else(|| io::Error::other("rt-ring: unsupported address family"))
}

fn last_err() -> io::Error {
    io::Error::last_os_error()
}

fn setsockopt_on(fd: RawFd, level: libc::c_int, name: libc::c_int) -> io::Result<()> {
    setsockopt_int(fd, level, name, 1)
}

/// Set an integer socket option.
pub(crate) fn setsockopt_int(
    fd: RawFd,
    level: libc::c_int,
    name: libc::c_int,
    value: libc::c_int,
) -> io::Result<()> {
    // SAFETY: `fd` is valid; `value` outlives the call.
    let rc = unsafe {
        libc::setsockopt(
            fd,
            level,
            name,
            (&value as *const libc::c_int).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rc < 0 {
        Err(last_err())
    } else {
        Ok(())
    }
}

/// The peer credentials of a connected Unix socket (`SO_PEERCRED`).
pub fn peer_cred(fd: RawFd) -> io::Result<Ucred> {
    let mut raw: libc::ucred = unsafe { zeroed() };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `raw` is a valid out-parameter of the right size.
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut raw as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc < 0 {
        return Err(last_err());
    }
    Ok(Ucred {
        pid: raw.pid,
        uid: raw.uid,
        gid: raw.gid,
    })
}

/// Set or clear `TCP_NODELAY` on a connected TCP socket.
pub fn set_nodelay(fd: RawFd, enable: bool) -> io::Result<()> {
    setsockopt_int(fd, libc::IPPROTO_TCP, libc::TCP_NODELAY, i32::from(enable))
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

/// Create a UDP socket bound to `addr`, non-blocking and close-on-exec. With
/// `reuse`, `SO_REUSEADDR` lets several sockets bind the same `addr:port`.
/// Data I/O goes through the ring (`SendTo`/`RecvMsg`); only the bind is a
/// syscall, mirroring [`listen_reuseport`].
pub fn udp_bind(addr: SocketAddr, reuse: bool) -> io::Result<RawFd> {
    let domain = if addr.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    };
    // SAFETY: a plain `socket(2)`.
    let fd = unsafe {
        libc::socket(
            domain,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(last_err());
    }
    if reuse {
        if let Err(e) = setsockopt_on(fd, libc::SOL_SOCKET, libc::SO_REUSEADDR) {
            // SAFETY: `fd` is valid and owned here.
            unsafe { libc::close(fd) };
            return Err(e);
        }
    }
    let sa = sockaddr_bytes(addr);
    // SAFETY: `fd` is valid and `sa` is a well-formed `sockaddr`.
    if unsafe { libc::bind(fd, sa.as_ptr().cast(), sa.len() as libc::socklen_t) } < 0 {
        let e = last_err();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    Ok(fd)
}

/// Parse raw `sockaddr` bytes (as `recvmsg`/`accept` write them) into an address.
pub fn parse_sockaddr(bytes: &[u8]) -> Option<SocketAddr> {
    if bytes.len() < 2 {
        return None;
    }
    let family = u16::from_ne_bytes([bytes[0], bytes[1]]) as libc::c_int;
    match family {
        libc::AF_INET if bytes.len() >= 8 => {
            let port = u16::from_be_bytes([bytes[2], bytes[3]]);
            let ip = Ipv4Addr::new(bytes[4], bytes[5], bytes[6], bytes[7]);
            Some(SocketAddr::V4(SocketAddrV4::new(ip, port)))
        }
        libc::AF_INET6 if bytes.len() >= 24 => {
            let port = u16::from_be_bytes([bytes[2], bytes[3]]);
            let flowinfo = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&bytes[8..24]);
            let ip = Ipv6Addr::from(octets);
            Some(SocketAddr::V6(SocketAddrV6::new(ip, port, flowinfo, 0)))
        }
        _ => None,
    }
}

/// The source address of a datagram delivered by a multishot-`recvmsg`
/// completion, given the payload [`BufRef`] the reactor produced for it. The
/// name field sits immediately before the payload, the header before that
/// (see [`recvmsg_payload`](crate::eval)).
pub fn recvmsg_source(arena: &[u8], payload: BufRef) -> Option<SocketAddr> {
    parse_sockaddr(recvmsg_name(arena, payload)?)
}

/// The raw source `sockaddr` name of a multishot-`recvmsg` completion from the
/// UDP buffer group (no control field between the name and payload).
pub fn recvmsg_name(arena: &[u8], payload: BufRef) -> Option<&[u8]> {
    recvmsg_name_before(arena, payload, 0)
}

fn recvmsg_name_before(arena: &[u8], payload: BufRef, control_len: usize) -> Option<&[u8]> {
    let name_off = (payload.offset as usize)
        .checked_sub(control_len)?
        .checked_sub(RECVMSG_NAME_LEN as usize)?;
    let header_off = name_off.checked_sub(RECVMSG_HEADER_LEN as usize)?;
    let namelen =
        u32::from_le_bytes(arena.get(header_off..header_off + 4)?.try_into().ok()?) as usize;
    if namelen > RECVMSG_NAME_LEN as usize {
        return None;
    }
    arena.get(name_off..name_off.checked_add(namelen)?)
}

/// The Unix source address of a datagram delivered by `RecvMsgFd`.
pub fn recvmsg_unix_source(arena: &[u8], payload: BufRef) -> Option<UnixAddress> {
    let name = recvmsg_name_before(arena, payload, RECVMSG_FD_CONTROL_LEN)?;
    UnixAddress::from_sockaddr(name)
}

/// Raw `sockaddr` bytes for an IP address.
pub fn sockaddr_bytes(addr: SocketAddr) -> Vec<u8> {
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
            // SAFETY: `sockaddr_in` is POD.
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
            // SAFETY: `sockaddr_in6` is POD.
            unsafe { as_bytes(&sa) }.to_vec()
        }
    }
}

/// Read a plain-old-data value as raw bytes.
///
/// # Safety
///
/// `T` must be POD with no padding-sensitive invariants; only ever called on
/// `sockaddr*` structs, for which this is the kernel ABI.
unsafe fn as_bytes<T>(value: &T) -> &[u8] {
    std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>())
}

#[cfg(test)]
mod tests;
