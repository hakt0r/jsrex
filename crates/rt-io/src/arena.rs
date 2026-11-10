//! Arena leases for `rt-io`.
//!
//! A read or write that is handed back as a [`BufRef`] must keep its memory
//! private until the caller releases the ref. A rotating cursor cannot know
//! that, so `rt-io` takes an arena lease per operation instead: a fresh
//! geometry is registered when none is pooled, and a returned lease goes back
//! to `rt-ring`'s pool only once its last ref is released
//! ([`Reactor::return_arena`] defers that while a slot is still in use).
//!
//! That makes concurrent reads of any size disjoint: two large reads never
//! share the one-slot oversized arena, because the first lease is still busy.
//!
//! [`BufRef`]: rt_ring::BufRef

use std::io;

use rt_ring::{ArenaId, Reactor};

/// Bytes per read granule. A file that fits here is returned from a one-slot
/// lease; a larger file gets a file-sized lease.
pub const READ_SLOT: usize = 1 << 20; // 1 MiB
/// Slots in the historical shared read arena. Kept for the public surface;
/// leases are one-slot and never alias.
pub const READ_COUNT: usize = 8;

/// A one-slot arena leased to one operation and returned on drop.
pub(crate) struct ArenaLease<'a> {
    reactor: &'a Reactor,
    id: ArenaId,
    slot: usize,
}

impl<'a> ArenaLease<'a> {
    /// Lease a one-slot arena of at least `need` bytes, rounded up to whole
    /// [`READ_SLOT`] granules so sequential calls reuse the same pooled arena.
    pub(crate) fn acquire(reactor: &'a Reactor, need: usize) -> io::Result<Self> {
        let slot = round_up(need);
        let id = reactor.acquire_arena(slot, 1)?;
        Ok(Self { reactor, id, slot })
    }

    /// The leased arena's id.
    pub(crate) fn id(&self) -> ArenaId {
        self.id
    }

    /// The leased arena's slot size in bytes.
    pub(crate) fn slot(&self) -> usize {
        self.slot
    }
}

impl Drop for ArenaLease<'_> {
    fn drop(&mut self) {
        self.reactor.return_arena(self.id);
    }
}

/// Round `need` up to a whole number of [`READ_SLOT`] granules (at least one).
fn round_up(need: usize) -> usize {
    need.max(1).div_ceil(READ_SLOT) * READ_SLOT
}
