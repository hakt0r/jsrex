use std::io;
use std::sync::atomic::{AtomicU16, Ordering};

use io_uring::{opcode, IoUring, Submitter};

use crate::arena::AlignedMem;
use crate::sqe::push;
use crate::ArenaId;

/// `struct io_uring_buf` is 16 bytes.
const BUF_ENTRY_SIZE: usize = 16;
/// Offset of the shared buffer ring's `tail` field (entry 0's `resv`).
const BUF_RING_TAIL_OFFSET: usize = 14;
/// User-data marker for internal (non-user) submissions. Never a valid slab id.
const INTERNAL_UD: u64 = u64::MAX;
/// Largest provided-buffer ring the kernel accepts.
const MAX_PBUF_RING_ENTRIES: usize = 32768;

#[repr(C)]
#[derive(Clone, Copy)]
struct BufEntry {
    addr: u64,
    len: u32,
    bid: u16,
    /// Overlaps the ring's `tail` for entry 0; never written directly.
    resv: u16,
}

/// A ring-mapped provided-buffer ring (`IORING_REGISTER_PBUF_RING`) whose data
/// lives in a registered arena (identified by `arena`).
pub(crate) struct ProvidedBufRing {
    ring_mem: AlignedMem,
    arena: ArenaId,
    slot: usize,
    entries: u16,
    mask: u16,
    tail: u16,
    bgid: u16,
}

impl ProvidedBufRing {
    fn new(entries: u16, slot: usize, arena: ArenaId, bgid: u16) -> io::Result<Self> {
        Ok(Self {
            ring_mem: AlignedMem::new(entries as usize * BUF_ENTRY_SIZE)?,
            arena,
            slot,
            entries,
            mask: entries - 1,
            tail: 0,
            bgid,
        })
    }

    /// Append one entry without publishing the tail.
    ///
    /// # Safety
    /// `bid < self.entries` and `base` points at `arena`'s memory.
    #[inline]
    unsafe fn append(&mut self, base: *const u8, bid: u16) {
        let idx = self.tail & self.mask;
        let entry = self.ring_mem.as_ptr().add(idx as usize * BUF_ENTRY_SIZE) as *mut BufEntry;
        (*entry).addr = base.add(bid as usize * self.slot) as u64;
        (*entry).len = self.slot as u32;
        (*entry).bid = bid;
        // `resv` is the tail for entry 0; leave it untouched.
        self.tail = self.tail.wrapping_add(1);
    }

    #[inline]
    fn publish(&self) {
        // Release so the kernel observes the entry writes before the new tail.
        unsafe {
            let tail = self.ring_mem.as_ptr().add(BUF_RING_TAIL_OFFSET) as *mut AtomicU16;
            (*tail).store(self.tail, Ordering::Release);
        }
    }

    fn arm_all(&mut self, base: *const u8) {
        for bid in 0..self.entries {
            unsafe { self.append(base, bid) };
        }
        self.publish();
    }

    /// Re-arm the given slots with a single tail advance (bulk, no syscall).
    fn rearm(&mut self, base: *const u8, bids: &[u16]) {
        for &bid in bids {
            if bid < self.entries {
                unsafe { self.append(base, bid) };
            }
        }
        self.publish();
    }

    fn register(&self, submitter: &Submitter<'_>) -> io::Result<()> {
        // SAFETY: `ring_mem` is page-aligned, live, and outlives the
        // registration (unregistered implicitly when the ring is dropped).
        unsafe {
            submitter.register_buf_ring_with_flags(
                self.ring_mem.as_ptr() as u64,
                self.entries,
                self.bgid,
                0,
            )
        }
    }
}

/// Classic `ProvideBuffers` fallback for recv, used only when the ring-mapped
/// provided-buffer ring cannot be registered.
pub(crate) struct ClassicPool {
    arena: ArenaId,
    slot: usize,
    entries: u16,
    bgid: u16,
}

impl ClassicPool {
    fn arm_all(&self, ring: &mut IoUring, base: *const u8) -> io::Result<()> {
        let entry = opcode::ProvideBuffers::new(
            base as *mut u8,
            self.slot as i32,
            self.entries,
            self.bgid,
            0,
        )
        .build()
        .user_data(INTERNAL_UD);
        push(ring, &entry)
    }

    fn rearm(&self, ring: &mut IoUring, base: *const u8, bids: &[u16]) -> io::Result<()> {
        for &bid in bids {
            if bid >= self.entries {
                continue;
            }
            let ptr = unsafe { base.add(bid as usize * self.slot) as *mut u8 };
            let entry = opcode::ProvideBuffers::new(ptr, self.slot as i32, 1, self.bgid, bid)
                .build()
                .user_data(INTERNAL_UD);
            push(ring, &entry)?;
        }
        Ok(())
    }
}

/// Where socket `Recv` gets its buffers from.
pub(crate) enum RecvSource {
    Ring(ProvidedBufRing),
    Classic(ClassicPool),
}

impl RecvSource {
    pub(crate) fn arena(&self) -> ArenaId {
        match self {
            RecvSource::Ring(r) => r.arena,
            RecvSource::Classic(c) => c.arena,
        }
    }

    pub(crate) fn slot(&self) -> usize {
        match self {
            RecvSource::Ring(r) => r.slot,
            RecvSource::Classic(c) => c.slot,
        }
    }

    pub(crate) fn is_classic(&self) -> bool {
        matches!(self, RecvSource::Classic(_))
    }

    /// Re-arm slots. On the ring-mapped path this is a pure memory write.
    pub(crate) fn rearm(
        &mut self,
        ring: &mut IoUring,
        base: *const u8,
        bids: &[u16],
    ) -> io::Result<()> {
        match self {
            RecvSource::Ring(r) => {
                r.rearm(base, bids);
                Ok(())
            }
            RecvSource::Classic(c) => c.rearm(ring, base, bids),
        }
    }
}

/// Set up the recv buffer source over the arena described by `count`/`slot`/`base`
/// in buffer group `bgid`. Prefers the ring-mapped provided buffer ring; falls
/// back to classic `ProvideBuffers`.
pub(crate) fn setup_recv(
    ring: &mut IoUring,
    count: usize,
    slot: usize,
    base: *const u8,
    arena_id: ArenaId,
    bgid: u16,
    prefer_buf_ring: bool,
) -> Option<RecvSource> {
    let entries = count as u16;
    if prefer_buf_ring && count <= MAX_PBUF_RING_ENTRIES && count.is_power_of_two() {
        if let Ok(mut pbr) = ProvidedBufRing::new(entries, slot, arena_id, bgid) {
            if pbr.register(&ring.submitter()).is_ok() {
                pbr.arm_all(base);
                return Some(RecvSource::Ring(pbr));
            }
        }
    }
    let classic = ClassicPool {
        arena: arena_id,
        slot,
        entries,
        bgid,
    };
    classic.arm_all(ring, base).ok()?;
    Some(RecvSource::Classic(classic))
}
