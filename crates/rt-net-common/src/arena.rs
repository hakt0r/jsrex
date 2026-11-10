//! Arena plumbing (ADR-0002).
//!
//! Inbound bytes are read from a registered receive arena; outbound bytes are
//! *built* into a registered transmit arena and handed to `Op::Send` as a
//! [`BufRef`], so the kernel reads them in place. This module owns the transmit
//! slot bookkeeping and the one documented, guarded raw-pointer write.

use std::io;
use std::sync::Arc;

use rt_ring::{ArenaId, BufRef, Reactor};

// The provided-buffer (receive) ring is a *shared* pool: the kernel draws one
// buffer per pending packet, and if the ring is empty when data arrives it
// terminates that connection's multishot `Recv` with `-ENOBUFS`. So the pool
// must cover the peak number of packets we can be handed at once, which under a
// keep-alive load is roughly the connection fan-out. `rt-net` re-arms on
// `-ENOBUFS` anyway (see `server::tick`), but sizing for the fan-out keeps that
// path off the steady-state hot path — otherwise every burst pays an ENOBUFS
// round-trip and the throughput collapses.

/// Receive-arena slot size. Covers a typical request (including moderate bodies)
/// in a single slot — the zero-copy path — with stitching reserved for larger
/// messages.
pub const RECV_SLOT: usize = 8_192;
/// Number of receive slots (power of two). Sized for up to ~1024 concurrent
/// connections with one outstanding packet each (the HTTP bench tops out at 512).
pub const RECV_COUNT: usize = 1024;
/// Transmit-arena slot size. Holds a typical response in one slot.
pub const TX_SLOT: usize = 16_384;
/// Number of transmit slots for a server (power of two). At most two slots per
/// connection (one in flight, one accumulating), so this covers ~512 connections.
pub const TX_COUNT: usize = 1024;

/// Register the receive arena once per reactor. The *first* arena registered
/// becomes the reactor's provided-buffer receive source
/// ([`Reactor::register_arena`]).
pub fn ensure_recv_arena(reactor: &Reactor) -> io::Result<ArenaId> {
    match reactor.recv_uses_buf_ring() {
        Some(_) => Ok(0), // already registered; arena 0 is the recv source
        None => reactor.register_arena(RECV_SLOT, RECV_COUNT),
    }
}

/// A transmit arena with a free-slot list.
///
/// A slot is handed out by [`alloc`](Self::alloc) and returned with
/// [`free`](Self::free) once its `Send` completes. While a slot is out, it is
/// exclusively owned by the caller, which is what makes
/// [`slice_mut`](Self::slice_mut) sound.
pub struct TxArena {
    reactor: Arc<Reactor>,
    id: ArenaId,
    slot_size: usize,
    total: usize,
    free: Vec<u32>,
}

impl TxArena {
    /// Create a transmit arena, reusing a pooled one of the same geometry when
    /// available. `count` must be a power of two (matching
    /// [`Reactor::register_arena`]'s rounding).
    pub fn new(reactor: Arc<Reactor>, slot_size: usize, count: usize) -> io::Result<Self> {
        assert!(
            count.is_power_of_two(),
            "arena count must be a power of two"
        );
        let id = reactor.acquire_arena(slot_size, count)?;
        Ok(Self {
            reactor,
            id,
            slot_size,
            total: count,
            free: (0..count as u32).rev().collect(),
        })
    }

    pub fn slot_size(&self) -> usize {
        self.slot_size
    }

    /// Take a free slot, or `None` if the arena is exhausted (backpressure).
    pub fn alloc(&mut self) -> Option<u32> {
        self.free.pop()
    }

    /// Return a slot to the free list once its send has completed.
    pub fn free(&mut self, slot: u32) {
        self.free.push(slot);
    }

    /// A mutable view of `len` bytes at byte offset `offset` within the arena.
    ///
    /// Takes `&mut self` so the borrow checker (and clippy) can see the
    /// exclusive access; the free-slot list guarantees the named slot is not
    /// concurrently in flight.
    ///
    /// # Panics
    ///
    /// Panics if `offset + len` exceeds the arena. Callers derive `offset` from
    /// a slot obtained via [`alloc`](Self::alloc) and `len <= slot_size`.
    pub fn slice_mut(&mut self, offset: usize, len: usize) -> &mut [u8] {
        assert!(offset + len <= self.slot_size * self.total);
        let base = self.reactor.arena_ptr(self.id) as *mut u8;
        // SAFETY: `offset + len` is within the arena allocation, which lives
        // until the reactor drops. The caller exclusively owns the slot (it was
        // removed from the free list), so no other live borrow aliases it.
        unsafe { std::slice::from_raw_parts_mut(base.add(offset), len) }
    }

    /// The `BufRef` naming `len` bytes starting `within` into `slot`.
    pub fn buf_ref(&self, slot: u32, within: usize, len: usize) -> BufRef {
        BufRef {
            arena: self.id,
            offset: (slot as usize * self.slot_size + within) as u32,
            len: len as u32,
        }
    }

    /// Byte offset of the start of `slot`.
    pub fn slot_offset(&self, slot: u32) -> usize {
        slot as usize * self.slot_size
    }
}

impl Drop for TxArena {
    fn drop(&mut self) {
        self.reactor.return_arena(self.id);
    }
}
