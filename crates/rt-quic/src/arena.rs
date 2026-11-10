//! A transmit arena over `rt-ring`'s registered arenas (ADR-0002, CONTRACTS §7).
//!
//! Every ciphertext datagram `quinn-proto` produces is copied **once** into a
//! slot here and submitted as `Op::SendTo { buf: BufRef }`, so the kernel reads
//! it in place. A slot is exclusively owned while out, which is what makes the
//! raw-pointer write sound. This mirrors `rt-net`'s `TxArena` minus the panic.

use std::io;
use std::sync::Arc;

use rt_ring::{ArenaId, BufRef, Reactor};

pub(crate) struct TxArena {
    reactor: Arc<Reactor>,
    id: ArenaId,
    slot: usize,
    total: usize,
    free: Vec<u32>,
}

impl TxArena {
    pub(crate) fn new(reactor: Arc<Reactor>, slot: usize, count: usize) -> io::Result<Self> {
        let id = reactor.acquire_arena(slot, count)?;
        let total = count.next_power_of_two();
        Ok(Self {
            reactor,
            id,
            slot,
            total,
            free: (0..total as u32).rev().collect(),
        })
    }

    pub(crate) fn alloc(&mut self) -> Option<u32> {
        self.free.pop()
    }

    pub(crate) fn free(&mut self, slot: u32) {
        self.free.push(slot);
    }

    pub(crate) fn has_free(&self) -> bool {
        !self.free.is_empty()
    }

    /// Copy `bytes` into `slot` from offset 0.
    pub(crate) fn write(&mut self, slot: u32, bytes: &[u8]) -> io::Result<()> {
        if slot as usize >= self.total || bytes.len() > self.slot {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt-quic: transmit slot out of range",
            ));
        }
        let base = self.reactor.arena_ptr(self.id) as *mut u8;
        // SAFETY: `slot * self.slot .. + bytes.len()` is within the arena, which
        // lives until the reactor drops, and `slot` is exclusively ours.
        let dst = unsafe {
            std::slice::from_raw_parts_mut(base.add(slot as usize * self.slot), bytes.len())
        };
        dst.copy_from_slice(bytes);
        Ok(())
    }

    pub(crate) fn buf_ref(&self, slot: u32, len: usize) -> BufRef {
        BufRef {
            arena: self.id,
            offset: (slot as usize * self.slot) as u32,
            len: len as u32,
        }
    }
}

impl Drop for TxArena {
    fn drop(&mut self) {
        self.reactor.return_arena(self.id);
    }
}
