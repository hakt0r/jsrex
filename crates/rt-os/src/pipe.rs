//! A child's pipe ends and the ring arenas they read from and write into.

use std::os::unix::io::RawFd;

use rt_ring::ArenaId;

/// Default pipe slot size (the "buffer control" knob).
pub const DEFAULT_BUF_SIZE: usize = 64 * 1024;

/// Slots per read pipe arena: up to this many chunks may be outstanding
/// (unreleased by JS) before a slot is reused and its old view is overwritten.
pub(crate) const SLOTS: u32 = 16;

/// Which standard output stream a read targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

impl Stream {
    /// Parse the JS integer tag (0 = stdout, 1 = stderr).
    pub fn parse(tag: u32) -> Option<Self> {
        match tag {
            0 => Some(Stream::Stdout),
            1 => Some(Stream::Stderr),
            _ => None,
        }
    }
}

/// A readable pipe end with its ring arena.
#[derive(Debug)]
pub struct ReadPipe {
    pub(crate) fd: RawFd,
    pub(crate) arena: ArenaId,
    slot_size: u32,
    cursor: u32,
    pub(crate) eof: bool,
}

impl ReadPipe {
    pub(crate) fn new(fd: RawFd, arena: ArenaId, slot_size: u32) -> Self {
        Self {
            fd,
            arena,
            slot_size,
            cursor: 0,
            eof: false,
        }
    }

    /// The next read to submit: `(fd, arena, slot, len)`, advancing the cursor.
    pub(crate) fn ticket(&mut self) -> Option<(RawFd, ArenaId, u32, u32)> {
        if self.eof {
            return None;
        }
        let slot = self.cursor;
        self.cursor = (self.cursor + 1) % SLOTS;
        Some((self.fd, self.arena, slot, self.slot_size))
    }
}

/// A writable pipe end with its staging arena.
#[derive(Debug)]
pub struct WritePipe {
    pub(crate) fd: RawFd,
    pub(crate) arena: ArenaId,
    pub(crate) slot_size: usize,
}
