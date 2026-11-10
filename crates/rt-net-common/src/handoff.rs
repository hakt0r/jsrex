//! Descriptor-plane handoff for bound UDP sockets (ADR-0007).
//!
//! A bound datagram socket's state lives in the kernel, so moving it between
//! runtimes in the same process only needs the descriptor plus the address and
//! connected flag this crate caches. The registry is process-global and typed:
//! one queue per developer-named channel, exactly like
//! [`rt_ring::net::handoff`].

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::os::unix::io::OwnedFd;
use std::sync::{Mutex, OnceLock};

/// The reactor-independent parts of a bound UDP socket.
pub struct UdpParts {
    fd: OwnedFd,
    local: SocketAddr,
    connected: bool,
}

impl UdpParts {
    pub fn new(fd: OwnedFd, local: SocketAddr, connected: bool) -> Self {
        Self {
            fd,
            local,
            connected,
        }
    }

    /// Take ownership of the descriptor.
    pub fn into_fd(self) -> OwnedFd {
        self.fd
    }

    /// The address the socket was bound to.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Whether the socket was connected before the move.
    pub fn is_connected(&self) -> bool {
        self.connected
    }
}

fn registry() -> &'static Mutex<HashMap<String, VecDeque<UdpParts>>> {
    static REG: OnceLock<Mutex<HashMap<String, VecDeque<UdpParts>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Queue `parts` on `channel` for a peer runtime to adopt.
pub fn send(channel: &str, parts: UdpParts) -> io::Result<()> {
    let mut reg = registry().lock().map_err(poisoned)?;
    reg.entry(channel.to_string()).or_default().push_back(parts);
    Ok(())
}

/// Take the next socket queued on `channel`, or `None` when none arrived yet.
pub fn recv(channel: &str) -> io::Result<Option<UdpParts>> {
    let mut reg = registry().lock().map_err(poisoned)?;
    Ok(reg.get_mut(channel).and_then(VecDeque::pop_front))
}

fn poisoned<T>(_: T) -> io::Error {
    io::Error::other("rt-net handoff: socket registry lock poisoned")
}
