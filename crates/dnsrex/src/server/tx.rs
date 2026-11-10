use std::io;
use std::sync::Arc;

use rt_ring::{ArenaId, BufRef, Reactor};

pub struct TxArena {
    reactor: Arc<Reactor>,
    id: ArenaId,
    slot_size: usize,
    free: Vec<u32>,
}

impl TxArena {
    pub fn new(reactor: Arc<Reactor>, slot_size: usize, count: usize) -> io::Result<Self> {
        let id = reactor.acquire_arena(slot_size, count)?;
        Ok(Self {
            reactor,
            id,
            slot_size,
            free: (0..count as u32).rev().collect(),
        })
    }

    pub fn alloc(&mut self) -> Option<u32> {
        self.free.pop()
    }

    pub fn free(&mut self, slot: u32) {
        self.free.push(slot);
    }

    pub fn slice_mut(&mut self, slot: u32, len: usize) -> &mut [u8] {
        debug_assert!(len <= self.slot_size);
        let offset = slot as usize * self.slot_size;
        let base = self.reactor.arena_ptr(self.id) as *mut u8;
        // SAFETY: the slot is exclusively owned by the caller, the arena lives
        // for the reactor, and `offset + len` is within the arena allocation.
        unsafe { std::slice::from_raw_parts_mut(base.add(offset), len) }
    }

    pub fn buf_ref(&self, slot: u32, len: usize) -> BufRef {
        BufRef {
            arena: self.id,
            offset: (slot as usize * self.slot_size) as u32,
            len: len as u32,
        }
    }

}

impl Drop for TxArena {
    fn drop(&mut self) {
        self.reactor.return_arena(self.id);
    }
}
