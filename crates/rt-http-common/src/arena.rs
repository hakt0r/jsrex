//! Arena plumbing (ADR-0002, CONTRACTS §7).
//!
//! `rt-http` reuses `rt-ring`'s registered arenas exactly as `rt-net` does. The
//! **ciphertext** receive path uses the reactor's provided-buffer ring (the first
//! arena registered on the reactor), so `Op::Recv` completions arrive as
//! [`BufRef`]s with no copy. Two further arenas belong to `rt-http`:
//!
//! * a **plaintext** arena — rustls decrypts directly *into* a slot here, so the
//!   plaintext a JS `Uint8Array` aliases is never copied out of the arena; and
//! * a **ciphertext transmit** arena — bytes rustls hands to `write_tls` are laid
//!   down here and submitted as `Op::Send { buf: BufRef }`, so the kernel encrypts
//!   in place.
//!
//! A [`SlotArena`] is one or more registered arenas ("chunks") of the same
//! geometry plus a free-slot list, mirroring `rt-net`'s private `TxArena`. While
//! a slot is out it is exclusively owned by its caller, which is what makes
//! [`Slice`] sound. Slot ids stay dense across chunks: chunk `n` owns ids
//! `n * capacity .. (n + 1) * capacity`.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};

use rt_ring::{ArenaId, BufRef, Reactor};

/// Receive (ciphertext) arena slot size. Must hold a full TLS record: a record is
/// at most `2^14` plaintext plus a small header and TLS 1.3 padding, so 32 KiB is
/// comfortably enough.
pub const RECV_SLOT: usize = 32 * 1024;
/// Receive slots (power of two). One armed multishot `Recv` per connection draws
/// from this pool. It is shared by every connection on the reactor — server
/// connections and outbound client sessions alike — so the engine's own ring
/// (rt-core) normally wins; this is the non-engine fallback.
pub const RECV_COUNT: usize = 1_024;
/// Plaintext arena slot size — a decrypted TLS record, so `2^14` plus slack.
pub const PLAIN_SLOT: usize = 32 * 1024;
/// Default plaintext slots for a server (one held per live connection). Sized
/// for expected concurrency, not the accept backlog: `ServeConfig::arena_slots`
/// overrides both counts.
pub const PLAIN_COUNT: usize = 1_024;
/// Ciphertext transmit slot size. Holds a full encrypted response burst.
pub const TX_SLOT: usize = 64 * 1024;
/// Default ciphertext transmit slots for a server (one per live connection).
pub const TX_COUNT: usize = 1_024;
/// Chunk cap for the server's plaintext pool. The configured chunk is the floor;
/// each extra chunk is another `PLAIN_COUNT × PLAIN_SLOT` (32 MiB by default), so
/// four chunks bound the pool at 128 MiB even during a pathological accept burst.
pub const MAX_PLAIN_CHUNKS: usize = 4;
/// Chunk cap for the server's ciphertext transmit pool, documenting the same
/// trade: four `TX_COUNT × TX_SLOT` chunks cap it at 256 MiB.
pub const MAX_TX_CHUNKS: usize = 4;

/// Request-body slot size for the arena-backed body path. A whole body that fits
/// is handed to JS as a view over registered arena memory, so no V8-owned buffer
/// is created per request (which is what drives V8's external-memory GCs).
pub const BODY_SLOT: usize = 1024 * 1024;
/// Body slots in the first chunk. The arena is created on first use, so an idle
/// server reserves nothing.
pub const BODY_COUNT: usize = 16;
/// Chunk cap for the body pool: four chunks bound it at 64 MiB per server.
pub const MAX_BODY_CHUNKS: usize = 4;

/// The reactor's provided-buffer receive arena, registering it if the reactor
/// has none yet. The *first* arena registered becomes the recv source
/// ([`Reactor::register_arena`]); if `rt-core` (or another crate) already
/// registered one, `Op::Recv` inherits it and we simply reuse it.
pub fn ensure_recv_arena(reactor: &Reactor) -> io::Result<ArenaId> {
    match reactor.recv_uses_buf_ring() {
        Some(_) => Ok(0), // already registered; the recv arena is whatever is armed
        None => reactor.register_arena(RECV_SLOT, RECV_COUNT),
    }
}

/// Cached base addresses for the arenas a server reads from. A registered
/// arena never moves, so resolving a [`BufRef`] costs no reactor lock on the
/// per-request path.
#[derive(Clone, Copy)]
pub struct ArenaBases<'a> {
    plain: Option<&'a SlotArena>,
    ktls_rx: Option<&'a SlotArena>,
    recv_arena: Option<ArenaId>,
    recv_base: usize,
}

impl<'a> ArenaBases<'a> {
    /// No cached addresses: every look-up falls back to the reactor.
    pub const fn none() -> Self {
        Self {
            plain: None,
            ktls_rx: None,
            recv_arena: None,
            recv_base: 0,
        }
    }

    pub fn new(
        plain: &'a SlotArena,
        ktls_rx: Option<&'a SlotArena>,
        recv_arena: ArenaId,
        recv_base: usize,
    ) -> Self {
        Self {
            plain: Some(plain),
            ktls_rx,
            recv_arena: Some(recv_arena),
            recv_base,
        }
    }

    pub fn base_of(&self, id: ArenaId) -> Option<usize> {
        self.plain
            .and_then(|arena| arena.base_of(id))
            .or_else(|| self.ktls_rx.and_then(|arena| arena.base_of(id)))
            .or_else(|| {
                self.recv_arena
                    .filter(|known| *known == id)
                    .map(|_| self.recv_base)
            })
            .filter(|base| *base != 0)
    }
}

/// Registered chunks of one geometry with a dense global free-slot list.
pub struct SlotArena {
    reactor: Arc<Reactor>,
    slot: usize,
    capacity: usize,
    chunks: Vec<ArenaId>,
    /// Base address of each chunk, captured at registration. A registered arena
    /// never moves, so resolving a slot needs no reactor lock.
    bases: Vec<usize>,
    free: Mutex<Vec<u32>>,
}

impl SlotArena {
    /// Acquire an arena of `count` slots of `slot` bytes (rounded up to a power
    /// of two by the reactor), reusing a pooled one of the same geometry when
    /// available so steady-state requests do no registration syscall.
    pub fn new(reactor: Arc<Reactor>, slot: usize, count: usize) -> io::Result<Self> {
        let id = reactor.acquire_arena(slot, count)?;
        let capacity = count.next_power_of_two();
        let mut arena = Self {
            reactor,
            slot,
            capacity,
            chunks: vec![id],
            bases: Vec::with_capacity(MAX_PLAIN_CHUNKS.max(1)),
            free: Mutex::new((0..capacity as u32).rev().collect()),
        };
        arena.remember_base(id);
        Ok(arena)
    }

    fn remember_base(&mut self, id: ArenaId) {
        let base = self.reactor.arena_ptr(id) as usize;
        self.bases.push(base);
    }

    /// The base address of chunk `id`, if this arena owns it.
    pub fn base_of(&self, id: ArenaId) -> Option<usize> {
        let chunk = self.chunks.iter().position(|&known| known == id)?;
        self.bases.get(chunk).copied().filter(|base| *base != 0)
    }

    pub fn id(&self) -> ArenaId {
        self.chunks.first().copied().unwrap_or_default()
    }

    pub fn slot_size(&self) -> usize {
        self.slot
    }

    /// Take a free slot, or `None` when every chunk is exhausted.
    pub fn alloc(&self) -> Option<u32> {
        self.free_slots().pop()
    }

    /// Take a free slot, registering one more chunk first when `alloc` is empty
    /// and `max_chunks` leaves room. Registration failure stays backpressure.
    pub fn alloc_growing(&mut self, max_chunks: usize) -> Option<u32> {
        self.alloc()
            .or_else(|| self.grow(max_chunks).then(|| self.alloc()).flatten())
    }

    /// Register one more chunk of this arena's geometry. Returns false at the
    /// chunk cap or when registration fails, so callers shed only then.
    pub fn grow(&mut self, max_chunks: usize) -> bool {
        if self.chunks.len() >= max_chunks {
            return false;
        }
        let Ok(id) = self.reactor.acquire_arena(self.slot, self.capacity) else {
            return false;
        };
        let chunk = self.chunks.len();
        self.chunks.push(id);
        self.remember_base(id);
        self.push_free(chunk);
        true
    }

    /// Return a slot to the free list; its global id already names the chunk.
    pub fn free(&self, slot: u32) {
        self.free_slots().push(slot);
    }

    /// Resolve a `(chunk base id, global byte offset)` pair — the shape the pump
    /// derives arithmetically — to the owning chunk and a chunk-local offset.
    pub fn locate(&self, id: ArenaId, offset: usize) -> (ArenaId, usize) {
        let Some(&base) = self.chunks.first() else {
            return (id, offset);
        };
        if id != base || offset < self.chunk_bytes() {
            return (id, offset);
        }
        let chunk = offset / self.chunk_bytes();
        match self.chunks.get(chunk) {
            Some(&chunk_id) => (chunk_id, offset % self.chunk_bytes()),
            None => (id, offset),
        }
    }

    pub fn contains(&self, id: ArenaId) -> bool {
        self.chunks.contains(&id)
    }

    /// A mutable view of `slot`'s whole slot.
    ///
    /// # Panics
    ///
    /// Panics if `slot` is out of range.
    pub fn slot_mut(&self, slot: u32) -> &mut [u8] {
        assert!(
            (slot as usize) < self.chunks.len() * self.capacity,
            "slot out of range"
        );
        let (chunk, index) = self.split(slot);
        let base = self.bases.get(chunk).copied().unwrap_or(0) as *mut u8;
        // SAFETY: `index * slot .. index * slot + slot` is within the chunk's
        // allocation, which lives until the reactor drops; `bases[chunk]` was
        // captured from that allocation at registration and it never moves. The
        // caller exclusively owns the slot (it was removed from the free list).
        unsafe { std::slice::from_raw_parts_mut(base.add(index * self.slot), self.slot) }
    }

    /// Copy `bytes` into `slot` starting `within` bytes into the slot.
    pub fn write_at(&self, slot: u32, within: usize, bytes: &[u8]) {
        let buf = self.slot_mut(slot);
        let end = within + bytes.len();
        buf[within..end].copy_from_slice(bytes);
    }

    /// The [`BufRef`] naming `len` bytes starting `within` into `slot`.
    pub fn buf_ref(&self, slot: u32, within: usize, len: usize) -> BufRef {
        let (chunk, index) = self.split(slot);
        BufRef {
            arena: self.chunks[chunk],
            offset: (index * self.slot + within) as u32,
            len: len as u32,
        }
    }

    fn split(&self, slot: u32) -> (usize, usize) {
        let slot = slot as usize;
        (slot / self.capacity, slot % self.capacity)
    }

    fn chunk_bytes(&self) -> usize {
        self.capacity * self.slot
    }

    fn push_free(&self, chunk: usize) {
        let base = (chunk * self.capacity) as u32;
        self.free_slots()
            .extend((base..base + self.capacity as u32).rev());
    }

    fn free_slots(&self) -> MutexGuard<'_, Vec<u32>> {
        self.free.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for SlotArena {
    fn drop(&mut self) {
        for id in &self.chunks {
            self.reactor.return_arena(*id);
        }
    }
}
