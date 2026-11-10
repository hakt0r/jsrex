//! Locating and connecting to the session bus.
//!
//! `$DBUS_SESSION_BUS_ADDRESS` is a `;`-separated list of `transport:params`
//! addresses; we use the first `unix:` one. A session bus uses either a
//! filesystem `path=` or a Linux `abstract=` name, and the abstract form has no
//! `std` API, so it is built as a `sockaddr_un` by hand with the crate's `libc`.

use std::io;
use std::os::unix::io::{FromRawFd, RawFd};
use std::os::unix::net::UnixStream;

const ENV: &str = "DBUS_SESSION_BUS_ADDRESS";
const SYSTEM_ENV: &str = "DBUS_SYSTEM_BUS_ADDRESS";
const SYSTEM_PATH: &str = "/run/dbus/system_bus_socket";

/// Connect to the first usable `unix:` address in the session-bus variable.
pub fn connect_session() -> io::Result<UnixStream> {
    let address = std::env::var(ENV).map_err(missing)?;
    let endpoint = address
        .split(';')
        .find_map(parse)
        .ok_or_else(|| io::Error::other("rt:desktop: dbus: no unix session bus address"))?;
    connect(&endpoint)
}

/// Connect to the system bus: `$DBUS_SYSTEM_BUS_ADDRESS` when set, otherwise the
/// well-known socket path.
pub fn connect_system() -> io::Result<UnixStream> {
    if let Ok(address) = std::env::var(SYSTEM_ENV) {
        if let Some(endpoint) = address.split(';').find_map(parse) {
            return connect(&endpoint);
        }
    }
    UnixStream::connect(SYSTEM_PATH)
}

enum Endpoint {
    Path(String),
    Abstract(String),
}

fn parse(entry: &str) -> Option<Endpoint> {
    let (transport, params) = entry.split_once(':')?;
    if transport != "unix" {
        return None;
    }
    params.split(',').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        match key {
            "path" => Some(Endpoint::Path(value.to_string())),
            "abstract" => Some(Endpoint::Abstract(value.to_string())),
            _ => None,
        }
    })
}

fn connect(endpoint: &Endpoint) -> io::Result<UnixStream> {
    match endpoint {
        Endpoint::Path(path) => UnixStream::connect(path),
        Endpoint::Abstract(name) => connect_abstract(name),
    }
}

fn connect_abstract(name: &str) -> io::Result<UnixStream> {
    let socket = raw_socket()?;
    match connect_raw(socket, name) {
        // SAFETY: `socket` is a fresh, connected AF_UNIX socket that nothing
        // else owns; `UnixStream` takes over the descriptor from here on.
        Ok(()) => Ok(unsafe { UnixStream::from_raw_fd(socket) }),
        Err(error) => {
            close(socket);
            Err(error)
        }
    }
}

fn raw_socket() -> io::Result<RawFd> {
    // SAFETY: fixed arguments; 0 selects the protocol for a stream socket.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(fd)
    }
}

fn connect_raw(fd: RawFd, name: &str) -> io::Result<()> {
    let mut address: libc::sockaddr_un = zeroed_sockaddr();
    let bytes = name.as_bytes();
    let name_offset = std::mem::size_of::<libc::sa_family_t>();
    if name_offset + 1 + bytes.len() > std::mem::size_of::<libc::sockaddr_un>() {
        return Err(io::Error::other("rt:desktop: dbus: abstract name too long"));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    address.sun_path[0] = 0; // leading NUL selects the abstract namespace
    for (index, byte) in bytes.iter().enumerate() {
        address.sun_path[index + 1] = *byte as libc::c_char;
    }
    let length = (name_offset + 1 + bytes.len()) as libc::socklen_t;
    // SAFETY: `address` is a fully initialized `sockaddr_un` of `length` bytes,
    // and `fd` is a live AF_UNIX socket for the duration of the call.
    let result = unsafe { libc::connect(fd, addr_ref(&address), length) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn zeroed_sockaddr() -> libc::sockaddr_un {
    // SAFETY: `sockaddr_un` is a plain C struct; all-zero is a valid value.
    unsafe { std::mem::zeroed() }
}

fn addr_ref(address: &libc::sockaddr_un) -> *const libc::sockaddr {
    std::ptr::from_ref(address).cast()
}

fn close(fd: RawFd) {
    // SAFETY: `fd` was returned by `socket` and is not otherwise owned.
    unsafe { libc::close(fd) };
}

fn missing(error: std::env::VarError) -> io::Error {
    io::Error::other(format!("rt:desktop: dbus: {ENV}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filesystem_path_is_parsed() {
        let endpoint = parse("unix:path=/run/user/1000/bus").expect("endpoint");
        assert!(matches!(endpoint, Endpoint::Path(p) if p == "/run/user/1000/bus"));
    }

    #[test]
    fn an_abstract_name_is_parsed() {
        let endpoint = parse("unix:abstract=/tmp/dbus-abc,guid=42").expect("endpoint");
        assert!(matches!(endpoint, Endpoint::Abstract(name) if name == "/tmp/dbus-abc"));
    }

    #[test]
    fn other_transports_and_junk_are_ignored() {
        assert!(parse("tcp:host=localhost").is_none());
        assert!(parse("unix:guid=42").is_none());
        assert!(parse("nonsense").is_none());
    }
}
