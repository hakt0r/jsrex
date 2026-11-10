use std::collections::VecDeque;
use std::io;

use rt_ring::{BufRef, Reactor};

use crate::arena::{ArenaBases, SlotArena};

/// An `io::Read` over ciphertext [`BufRef`]s from the reactor's receive arena.
///
/// rustls copies the bytes it pulls out into its deframer; the adapter releases
/// each ref back to the provided-buffer ring once fully consumed. When the queue
/// is empty it returns `WouldBlock` (never `Ok(0)`, which rustls would read as a
/// clean EOF).
pub struct CipherIn<'a> {
    reactor: &'a Reactor,
    bases: ArenaBases<'a>,
    pub queue: VecDeque<BufRef>,
    /// Bytes of `queue.front()` already handed out.
    pub off: usize,
}

impl<'a> CipherIn<'a> {
    pub fn new(
        reactor: &'a Reactor,
        bases: ArenaBases<'a>,
        queue: VecDeque<BufRef>,
        off: usize,
    ) -> Self {
        Self {
            reactor,
            bases,
            queue,
            off,
        }
    }
}

impl io::Read for CipherIn<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        let Some(front) = self.queue.front().copied() else {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-http: no ciphertext",
            ));
        };
        let base = match self.bases.base_of(front.arena) {
            Some(base) => base,
            None => self.reactor.arena_ptr(front.arena) as usize,
        };
        if base == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rt-http: unknown ciphertext arena",
            ));
        }
        let start = front.offset as usize + self.off;
        let end = front.offset as usize + front.len as usize;
        let n = (end - start).min(out.len());
        // SAFETY: the arena allocation lives until the reactor drops, which the
        // server holds; `start + n` is inside the `BufRef` the kernel delivered.
        let bytes = unsafe { std::slice::from_raw_parts((base as *const u8).add(start), n) };
        out[..n].copy_from_slice(bytes);
        self.off += n;
        if self.off >= front.len as usize {
            self.queue.pop_front();
            self.reactor.release(front);
            self.off = 0;
        }
        Ok(n)
    }
}

/// An `io::Write` that lays ciphertext down in a transmit-arena slot, so the
/// kernel sends it in place via `Op::Send { buf: BufRef }`.
pub struct CipherOut<'a> {
    arena: &'a SlotArena,
    slot: u32,
    /// Bytes already in the slot (start offset for this call).
    pub offset: usize,
    /// Slot capacity; writes past it return `WouldBlock`.
    cap: usize,
}

impl<'a> CipherOut<'a> {
    pub fn new(arena: &'a SlotArena, slot: u32, offset: usize) -> Self {
        Self {
            arena,
            slot,
            offset,
            cap: arena.slot_size(),
        }
    }
}

impl io::Write for CipherOut<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let room = self.cap - self.offset;
        if room == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-http: tx slot full",
            ));
        }
        let n = buf.len().min(room);
        self.arena.write_at(self.slot, self.offset, &buf[..n]);
        self.offset += n;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
