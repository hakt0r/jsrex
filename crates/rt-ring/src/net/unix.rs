use std::io;
use std::mem::{size_of, zeroed};
use std::os::unix::io::RawFd;

use super::{last_err, setsockopt_int};

/// A Unix stream address: a filesystem path or a Linux abstract name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnixAddress {
    Path(String),
    Abstract(String),
}

impl UnixAddress {
    /// Raw `sockaddr_un` bytes for `connect(2)`.
    /// Parse raw `sockaddr_un` bytes as returned by `recvmsg`/`getsockname`.
    pub fn from_sockaddr(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 2 {
            return None;
        }
        let family = u16::from_ne_bytes([bytes[0], bytes[1]]) as libc::c_int;
        if family != libc::AF_UNIX {
            return None;
        }
        let path = &bytes[2..];
        if path.is_empty() {
            return None;
        }
        if path[0] == 0 {
            let name = &path[1..];
            let end = name.iter().position(|byte| *byte == 0).unwrap_or(name.len());
            Some(UnixAddress::Abstract(
                String::from_utf8_lossy(&name[..end]).into_owned(),
            ))
        } else {
            let end = path.iter().position(|byte| *byte == 0).unwrap_or(path.len());
            Some(UnixAddress::Path(
                String::from_utf8_lossy(&path[..end]).into_owned(),
            ))
        }
    }

    /// Raw `sockaddr_un` bytes for `bind`/`connect`/`sendto`.
    pub fn sockaddr(&self) -> io::Result<Vec<u8>> {
        match self {
            UnixAddress::Path(path) => {
                let bytes = path.as_bytes();
                if bytes.is_empty() {
                    return Err(invalid("unix socket path is empty"));
                }
                let mut sa: libc::sockaddr_un = unsafe { zeroed() };
                if bytes.len() + 1 > sa.sun_path.len() {
                    return Err(invalid("unix socket path too long"));
                }
                sa.sun_family = libc::AF_UNIX as libc::sa_family_t;
                for (index, byte) in bytes.iter().enumerate() {
                    sa.sun_path[index] = *byte as libc::c_char;
                }
                let len = size_of::<libc::sa_family_t>() + bytes.len() + 1;
                // SAFETY: the first `len` bytes of `sa` are initialized.
                Ok(unsafe { as_bytes(&sa) }[..len].to_vec())
            }
            UnixAddress::Abstract(name) => {
                let bytes = name.as_bytes();
                if bytes.is_empty() {
                    return Err(invalid("unix abstract name is empty"));
                }
                if bytes.len() + 1 > 108 {
                    return Err(invalid("unix abstract name too long"));
                }
                let mut sa: libc::sockaddr_un = unsafe { zeroed() };
                sa.sun_family = libc::AF_UNIX as libc::sa_family_t;
                sa.sun_path[0] = 0;
                for (index, byte) in bytes.iter().enumerate() {
                    sa.sun_path[index + 1] = *byte as libc::c_char;
                }
                let len = size_of::<libc::sa_family_t>() + 1 + bytes.len();
                // SAFETY: the first `len` bytes of `sa` are initialized.
                Ok(unsafe { as_bytes(&sa) }[..len].to_vec())
            }
        }
    }
}

fn unix_socket_of(kind: libc::c_int) -> io::Result<RawFd> {
    // SAFETY: a plain `socket(2)`.
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            kind | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            0,
        )
    };
    if fd < 0 {
        return Err(last_err());
    }
    Ok(fd)
}

/// A fresh non-blocking, close-on-exec `AF_UNIX` stream socket. The caller
/// connects it with the ring's `Connect` op and owns the descriptor.
pub fn unix_socket() -> io::Result<RawFd> {
    unix_socket_of(libc::SOCK_STREAM)
}

/// A fresh non-blocking, close-on-exec `AF_UNIX` datagram socket.
pub fn unix_datagram_socket() -> io::Result<RawFd> {
    unix_socket_of(libc::SOCK_DGRAM)
}

/// Bind `fd` to a Unix path or abstract address.
pub fn bind_unix(fd: RawFd, address: &UnixAddress) -> io::Result<()> {
    let sa = address.sockaddr()?;
    // SAFETY: `fd` is valid and `sa` is a well-formed `sockaddr_un`.
    let rc = unsafe { libc::bind(fd, sa.as_ptr().cast(), sa.len() as libc::socklen_t) };
    if rc < 0 {
        Err(last_err())
    } else {
        Ok(())
    }
}

/// Mark `fd` listening with `backlog`.
pub fn listen_fd(fd: RawFd, backlog: i32) -> io::Result<()> {
    // SAFETY: `fd` is a valid socket.
    let rc = unsafe { libc::listen(fd, backlog) };
    if rc < 0 {
        Err(last_err())
    } else {
        Ok(())
    }
}

/// Enable `SO_PASSCRED` so `recvmsg` reports `SCM_CREDENTIALS`.
pub fn set_pass_cred(fd: RawFd, enable: bool) -> io::Result<()> {
    setsockopt_int(
        fd,
        libc::SOL_SOCKET,
        libc::SO_PASSCRED,
        i32::from(enable),
    )
}

/// The local Unix address bound to `fd`.
pub fn unix_local_address(fd: RawFd) -> io::Result<UnixAddress> {
    let mut storage: libc::sockaddr_storage = unsafe { zeroed() };
    let mut len = size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    let ptr = &mut storage as *mut libc::sockaddr_storage as *mut libc::sockaddr;
    if unsafe { libc::getsockname(fd, ptr, &mut len) } < 0 {
        return Err(last_err());
    }
    // SAFETY: `len` bytes of `storage` were initialized by `getsockname`.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            (&storage as *const libc::sockaddr_storage).cast::<u8>(),
            len as usize,
        )
    };
    UnixAddress::from_sockaddr(bytes)
        .ok_or_else(|| io::Error::other("rt-ring: not a Unix socket address"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// # Safety
/// `T` must be POD; only called on `sockaddr_un`.
unsafe fn as_bytes<T>(value: &T) -> &[u8] {
    std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>())
}
