use std::collections::HashMap;
use std::io;
use std::os::unix::io::{AsRawFd, OwnedFd, RawFd};
use std::sync::{Mutex, OnceLock};

use super::{recv_fd, send_fd, socketpair};

struct Channel {
    /// The end the *sender* (parent/acceptor) writes descriptors to.
    send: OwnedFd,
    /// The end the *receiver* (worker) reads descriptors from.
    recv: OwnedFd,
}

fn registry() -> &'static Mutex<HashMap<String, Channel>> {
    static REG: OnceLock<Mutex<HashMap<String, Channel>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Create the named channel if it does not exist. Idempotent, so either side
/// may call it first.
pub fn open(name: &str) -> io::Result<()> {
    let mut reg = registry().lock().unwrap();
    if reg.contains_key(name) {
        return Ok(());
    }
    let (send, recv) = socketpair()?;
    reg.insert(name.to_string(), Channel { send, recv });
    Ok(())
}

/// Whether the named channel exists.
pub fn exists(name: &str) -> bool {
    registry().lock().unwrap().contains_key(name)
}

/// Send `fd` on the named channel (creating it if needed) with `SCM_RIGHTS`.
pub fn send(name: &str, fd: RawFd) -> io::Result<()> {
    open(name)?;
    let reg = registry().lock().unwrap();
    let channel = reg
        .get(name)
        .ok_or_else(|| io::Error::other("rt-ring handoff: channel vanished"))?;
    send_fd(channel.send.as_raw_fd(), fd)
}

/// Receive a descriptor from the named channel, or `Ok(None)` if none is
/// ready (the channel is non-blocking) or the channel does not exist yet.
pub fn recv(name: &str) -> io::Result<Option<OwnedFd>> {
    let reg = registry().lock().unwrap();
    match reg.get(name) {
        Some(channel) => recv_fd(channel.recv.as_raw_fd()),
        None => Ok(None),
    }
}

/// Close and drop the named channel. Returns whether it existed.
pub fn close(name: &str) -> bool {
    registry().lock().unwrap().remove(name).is_some()
}
