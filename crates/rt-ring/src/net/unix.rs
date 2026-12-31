use std::io;
use std::mem::{size_of, zeroed};
use std::os::unix::io::RawFd;

use super::last_err;

/// A Unix stream address: a filesystem path or a Linux abstract name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnixAddress {
    Path(String),
    Abstract(String),
}

impl UnixAddress {
    /// Raw `sockaddr_un` bytes for `connect(2)`.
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

/// A fresh non-blocking, close-on-exec `AF_UNIX` stream socket. The caller
/// connects it with the ring's `Connect` op and owns the descriptor.
pub fn unix_socket() -> io::Result<RawFd> {
    // SAFETY: a plain `socket(2)`.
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
    Ok(fd)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// # Safety
/// `T` must be POD; only called on `sockaddr_un`.
unsafe fn as_bytes<T>(value: &T) -> &[u8] {
    std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>())
}
