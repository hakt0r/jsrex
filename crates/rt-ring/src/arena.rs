use std::alloc::{alloc_zeroed, dealloc, Layout};
use std::io;

use io_uring::{opcode, types};

use crate::eval::Pending;
use crate::reactor::Reactor;
use crate::sqe::{fd_new, lock, push_and_submit};
use crate::{ArenaId, BufRef, FdRef, OpId, EXTERNAL_BASE, RECV_BUF_GROUP};

/// A page-aligned heap allocation. Its address is stable for its whole life,
/// which is what lets arenas be registered with the kernel and aliased by JS.
pub(crate) struct AlignedMem {
    ptr: *mut u8,
    layout: Layout,
    len: usize,
}

impl AlignedMem {
    pub(crate) fn new(len: usize) -> io::Result<Self> {
        let page = page_size();
        let bytes = len
            .max(1)
            .div_ceil(page)
            .checked_mul(page)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "arena too large"))?;
        let layout = Layout::from_size_align(bytes, page)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad arena layout"))?;
        // SAFETY: `layout` has non-zero size (>= page).
        let ptr = unsafe { alloc_zeroed(layout) };
        if ptr.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::OutOfMemory,
                "arena allocation failed",
            ));
        }
        Ok(Self { ptr, layout, len })
    }

    #[inline]
    pub(crate) fn as_ptr(&self) -> *const u8 {
        self.ptr
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub(crate) fn iovec(&self) -> libc::iovec {
        libc::iovec {
            iov_base: self.ptr as *mut libc::c_void,
            iov_len: self.len,
        }
    }
}

impl Drop for AlignedMem {
    fn drop(&mut self) {
        // SAFETY: `ptr`/`layout` came from `alloc_zeroed` and are unchanged.
        unsafe { dealloc(self.ptr, self.layout) };
    }
}

// SAFETY: `AlignedMem` uniquely owns a page-aligned heap allocation and exposes
// no interior mutability to safe Rust; the raw pointer is private and is only
// dereferenced (a) by the owning thread while it holds the reactor's state
// mutex, (b) by the kernel, which reads/writes through the fixed-buffer or
// buffer-ring registration while the ring is live, or (c) through the
// `arena()`/`arena_ptr()` views, which are derived from a `&Reactor` and are
// therefore subject to the same single-threaded ownership. The reactor is
// strictly one-per-runtime-thread: an arena is never aliased from another
// thread, only ever moved together with the reactor that owns it. `Send`
// (move-between-threads) is therefore sound; we deliberately do NOT implement
// `Sync`, because sharing `&AlignedMem` across threads would race with the
// kernel's writes and with the ring tail update.
unsafe impl Send for AlignedMem {}

/// A registered arena: `count` slots of `slot` bytes each.
pub(crate) struct Arena {
    pub(crate) mem: AlignedMem,
    pub(crate) slot: usize,
    pub(crate) count: usize,
    /// Per-slot reference count. A slot is re-armed to the recv buffer ring only
    /// when its count drops to zero.
    pub(crate) refs: Vec<u32>,
    /// Index into the registered fixed-buffer table, if registration succeeded.
    pub(crate) fixed_index: Option<u16>,
}

impl Arena {
    #[inline]
    pub(crate) fn slot_of(&self, offset: u32) -> Option<u32> {
        if self.slot == 0 {
            return None;
        }
        let idx = offset as usize / self.slot;
        (idx < self.count).then_some(idx as u32)
    }
}

/// A caller-owned external memory region addressable as an arena.
#[derive(Clone, Copy)]
pub(crate) struct ExtMem {
    pub(crate) ptr: *const u8,
    pub(crate) len: usize,
}
// SAFETY: the pointer names memory the caller guarantees stays live until the
// send that reads it completes; the reactor only dereferences it while building
// and reaping SQEs.
unsafe impl Send for ExtMem {}

fn check_arena(slot: usize, count: usize) -> io::Result<()> {
    if slot == 0 || count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "arena slot and count must be non-zero",
        ));
    }
    Ok(())
}

impl Reactor {
    /// Register a page-aligned arena of `count` slots of `slot` bytes. It is
    /// stable for the reactor's lifetime and registered with the kernel as a
    /// fixed buffer (for read/write). The first arena registered here also backs
    /// the provided-buffer ring used by socket `Recv`.
    ///
    /// `count` is rounded up to a power of two.
    pub fn register_arena(&self, slot: usize, count: usize) -> io::Result<ArenaId> {
        check_arena(slot, count)?;
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        let id = inner.add_arena(slot, count)?;
        if inner.recv.is_none() {
            inner.recv = inner.setup_source(id, RECV_BUF_GROUP);
        }
        Ok(id)
    }

    /// Register an arena that is never the provided-buffer receive source.
    /// Non-network consumers (timers, watches, transmit, scratch reads) use this
    /// so a runtime that never opens a socket does not register a large recv
    /// arena at startup.
    pub fn register_plain_arena(&self, slot: usize, count: usize) -> io::Result<ArenaId> {
        check_arena(slot, count)?;
        let mut guard = lock(&self.inner);
        guard.add_arena(slot, count)
    }

    /// Register the provided-buffer receive arena of `count` slots of `slot`
    /// bytes, or return the arena already serving that role.
    pub fn ensure_recv_arena(&self, slot: usize, count: usize) -> io::Result<ArenaId> {
        check_arena(slot, count)?;
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        if let Some(existing) = inner.recv_arena() {
            return Ok(existing);
        }
        let id = inner.add_arena(slot, count)?;
        inner.recv = inner.setup_source(id, RECV_BUF_GROUP);
        if inner.recv.is_none() {
            inner.free_arena(id);
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "could not arm the provided-buffer receive ring",
            ));
        }
        Ok(id)
    }

    /// The whole arena as a slice — the stable base pointer JS aliases once.
    pub fn arena(&self, id: ArenaId) -> &[u8] {
        let (ptr, len) = {
            let guard = lock(&self.inner);
            match guard.arena(id) {
                Some(a) => (a.mem.as_ptr(), a.mem.len()),
                None => return &[],
            }
        };
        // SAFETY: the arena's allocation lives until the `Reactor` drops, which
        // cannot happen while `&self` (and thus this borrow) is alive. The
        // memory is only ever written by the kernel while a slot is in flight,
        // never freed or moved.
        unsafe { std::slice::from_raw_parts(ptr, len) }
    }

    /// The arena's stable base pointer.
    pub fn arena_ptr(&self, id: ArenaId) -> *const u8 {
        let guard = lock(&self.inner);
        guard
            .arena(id)
            .map(|a| a.mem.as_ptr())
            .unwrap_or(std::ptr::null())
    }

    /// The [`BufRef`]s produced by a completed op, in order. Replaces
    /// `take_data`/`take_data_all`. The caller owns each returned ref and must
    /// [`release`](Self::release) it when done.
    pub fn take_refs(&self, id: OpId) -> Vec<BufRef> {
        let mut out = Vec::new();
        self.take_refs_into(id, &mut out);
        out
    }

    /// Like [`take_refs`](Self::take_refs) but appends into a caller-owned
    /// scratch `Vec`, so the per-request reap path allocates nothing.
    pub fn take_refs_into(&self, id: OpId, out: &mut Vec<BufRef>) {
        let mut guard = lock(&self.inner);
        let ready = &mut guard.ready;
        let mut i = 0;
        while i < ready.len() {
            if ready[i].0 == id {
                out.push(ready.remove(i).1);
            } else {
                i += 1;
            }
        }
    }

    /// Mark a delivered [`BufRef`] consumed. Its slot returns to the pool on the
    /// next [`reclaim`](Self::reclaim) — once per drain, never per-buffer.
    pub fn release(&self, r: BufRef) {
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        let slot = inner.arena(r.arena).and_then(|a| a.slot_of(r.offset));
        if let Some(slot) = slot {
            inner.release_slot(r.arena, slot);
        }
    }

    /// Take a ref on a slot so its arena cannot be dropped while a caller holds a
    /// view of it. Balanced by [`release`](Self::release).
    pub fn acquire(&self, r: BufRef) {
        let mut guard = lock(&self.inner);
        let slot = guard.arena(r.arena).and_then(|a| a.slot_of(r.offset));
        if let Some(slot) = slot {
            guard.acquire(r.arena, slot);
        }
    }

    /// Free arena `id` once no slot in it is in use, unregistering its fixed
    /// buffer in place so no in-flight op's index shifts. While a view still
    /// aliases the arena the drop is deferred to the next [`reclaim`] pass.
    /// Returns false for the internal recv/statx arenas and unknown ids.
    ///
    /// [`reclaim`]: Self::reclaim
    pub fn drop_arena(&self, id: ArenaId) -> bool {
        lock(&self.inner).drop_arena(id)
    }

    /// Return every freed slot to the pool in one pass: recv slots are re-armed
    /// into the provided-buffer ring with a single bulk tail advance (no syscall
    /// on the ring-mapped path). Returns how many slots came back. Called once
    /// per drain/tick, after all releases of the tick have been recorded.
    pub fn reclaim(&self) -> usize {
        lock(&self.inner).reclaim()
    }

    #[cfg(test)]
    pub(crate) fn arena_slots_in_use(&self, id: ArenaId) -> usize {
        let guard = lock(&self.inner);
        guard
            .arena(id)
            .map(|a| a.refs.iter().filter(|&&r| r > 0).count())
            .unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn arena_exists(&self, id: ArenaId) -> bool {
        lock(&self.inner).arena(id).is_some()
    }

    /// Submit a read that writes directly into arena `arena`, slot `slot`, at
    /// file `offset`. The completion yields a [`BufRef`] via
    /// [`Self::take_refs`]. No bytes are copied.
    pub fn submit_read_into(
        &self,
        fd: FdRef,
        arena: ArenaId,
        slot: u32,
        len: u32,
        offset: u64,
    ) -> io::Result<OpId> {
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;

        let (a_slot, a_count, fixed, base) = match inner.arena(arena) {
            Some(a) => (a.slot, a.count, a.fixed_index, a.mem.as_ptr()),
            None => return Err(io::Error::new(io::ErrorKind::InvalidInput, "unknown arena")),
        };
        if slot as usize >= a_count {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "arena slot out of range",
            ));
        }
        if len as usize > a_slot {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "read length exceeds arena slot",
            ));
        }

        let id = inner.slab.alloc();
        // SAFETY: slot offset is within the arena's allocation (checked above).
        let ptr = unsafe { base.add(slot as usize * a_slot) as *mut u8 };
        let entry = match fixed {
            Some(idx) => fd_new!(fd, opcode::ReadFixed::new, ptr, len, idx)
                .offset(offset)
                .build()
                .user_data(id),
            None => fd_new!(fd, opcode::Read::new, ptr, len)
                .offset(offset)
                .build()
                .user_data(id),
        };

        inner.slab.set_pending(id, Pending::Read { arena, slot });
        inner.acquire(arena, slot);
        if let Err(e) = push_and_submit(&mut inner.ring, &entry) {
            inner.slab.take_pending(id);
            inner.slab.free(id);
            inner.release_slot(arena, slot);
            return Err(e);
        }
        Ok(id)
    }

    /// Register caller-owned memory (a JS `ArrayBuffer`/`SharedArrayBuffer`
    /// backing store, etc.) as an **external arena**, so a [`BufRef`] can name it
    /// for `Op::Send`/`Op::Write`. The reactor does **not** own the memory: the
    /// caller must keep it live until every op reading it has completed.
    pub fn register_external(&self, ptr: *const u8, len: usize) -> ArenaId {
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        let id = EXTERNAL_BASE + inner.next_ext;
        inner.next_ext += 1;
        inner.ext.insert(id, ExtMem { ptr, len });
        id
    }

    /// Drop an external arena once no in-flight op references it.
    pub fn unregister_external(&self, id: ArenaId) {
        lock(&self.inner).ext.remove(&id);
    }

    /// Copy an external arena's bytes out (used only off the zero-copy path, e.g.
    /// to materialize a body for TLS, which must encrypt).
    pub fn external_bytes(&self, id: ArenaId) -> Option<Vec<u8>> {
        let guard = lock(&self.inner);
        let ext = guard.ext.get(&id)?;
        // SAFETY: the caller guarantees the region is live (it is pinned until
        // the send completes); we only read it.
        Some(unsafe { std::slice::from_raw_parts(ext.ptr, ext.len) }.to_vec())
    }
}

fn page_size() -> usize {
    // SAFETY: `sysconf` is always safe to call.
    let v = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if v > 0 {
        v as usize
    } else {
        4096
    }
}
