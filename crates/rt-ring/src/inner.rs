use std::collections::HashMap;
use std::io;

use io_uring::IoUring;

use crate::arena::{AlignedMem, Arena, ExtMem};
use crate::eval::Slab;
use crate::recv::{setup_recv, RecvSource};
use crate::{ArenaId, BufRef, Completion, OpId};

/// A returned arena kept for reuse, tagged with its geometry so only a matching
/// request is served from it.
pub(crate) struct PooledArena {
    pub(crate) slot: usize,
    pub(crate) count: usize,
    pub(crate) id: ArenaId,
}

/// Upper bound on arenas pooled per geometry. Past this a returned arena is
/// freed outright, so a burst of concurrent requests does not pin memory for
/// the reactor's whole life.
const POOL_LIMIT: usize = 8;
/// Total bytes the reuse pool may hold. The geometry set is unbounded (one
/// arena per requested size), so a per-geometry cap alone leaves one arena of
/// every shape ever used resident for the process's life.
const POOL_BYTES_MAX: usize = 64 * 1024 * 1024;

pub(crate) struct Inner {
    pub(crate) ring: IoUring,
    pub(crate) slab: Slab,
    /// Payload refs for completed ops, in arrival order.
    pub(crate) ready: Vec<(OpId, BufRef)>,
    /// Completions reaped by one waiter but not meant for it. They are handed
    /// back out by the next [`drain`](crate::Reactor::drain), so two concurrent
    /// async ops cannot steal each other's completions.
    pub(crate) retained: Vec<Completion>,
    /// Completions an awaiter could not route; the next tick takes them first.
    pub(crate) deferred: Vec<Completion>,
    /// Arenas by id. A dropped arena leaves a `None` tombstone so every other
    /// id (and its fixed-buffer index) stays valid for in-flight ops.
    pub(crate) arenas: Vec<Option<Arena>>,
    /// Tombstoned ids, reused by the next [`add_arena`] so the table stays
    /// bounded under sustained register/drop churn.
    pub(crate) free_ids: Vec<ArenaId>,
    /// Arenas asked to be freed while a slot was still in use; [`reclaim`] frees
    /// them once their refcounts reach zero.
    pub(crate) pending_drop: Vec<ArenaId>,
    /// Returned arenas available for reuse, by geometry. The register/drop churn
    /// of per-request arenas is replaced by handing a matching arena back out.
    pub(crate) pool: Vec<PooledArena>,
    /// Arenas asked to return to [`pool`] while a slot was still in use;
    /// [`reclaim`] pools them once their refcounts reach zero.
    pub(crate) pending_pool: Vec<ArenaId>,
    /// Caller-owned external memory regions, addressable as arenas.
    pub(crate) ext: HashMap<ArenaId, ExtMem>,
    pub(crate) next_ext: u32,
    /// Internal arena backing `Statx` results.
    pub(crate) statx_arena: ArenaId,
    pub(crate) recv: Option<RecvSource>,
    /// Dedicated multicast-`recvmsg` (UDP) buffer source, in
    /// [`UDP_RECV_BUF_GROUP`](crate::UDP_RECV_BUF_GROUP). Sized for a full
    /// datagram so large datagrams are not truncated by the TCP recv pool.
    pub(crate) udp_recv: Option<RecvSource>,
    /// Test hook: when false, force the classic recv fallback.
    pub(crate) prefer_buf_ring: bool,
    pub(crate) cq_scratch: Vec<(u64, i32, u32)>,
    /// Batched SQEs pushed but not yet handed to the kernel. `submit()` always
    /// syscalls, so an empty batch must not enter a second time in the same tick.
    pub(crate) sq_dirty: bool,
    pub(crate) rearm_scratch: Vec<u16>,
    pub(crate) udp_rearm_scratch: Vec<u16>,
    /// Count of `register_buffers`/`register_buffers_update` syscalls issued,
    /// for asserting that steady-state traffic stops registering arenas.
    pub(crate) reg_syscalls: u64,
}

impl Inner {
    pub(crate) fn arena(&self, id: ArenaId) -> Option<&Arena> {
        self.arenas.get(id as usize).and_then(Option::as_ref)
    }

    pub(crate) fn arena_mut(&mut self, id: ArenaId) -> Option<&mut Arena> {
        self.arenas.get_mut(id as usize).and_then(Option::as_mut)
    }

    pub(crate) fn recv_arena(&self) -> Option<ArenaId> {
        self.recv.as_ref().map(|r| r.arena())
    }

    pub(crate) fn udp_recv_arena(&self) -> Option<ArenaId> {
        self.udp_recv.as_ref().map(|r| r.arena())
    }

    pub(crate) fn acquire(&mut self, arena: ArenaId, slot: u32) {
        if let Some(a) = self.arena_mut(arena) {
            if let Some(r) = a.refs.get_mut(slot as usize) {
                *r = r.saturating_add(1);
            }
        }
    }

    /// Release every payload ref `op` delivered but nobody took. Called when
    /// the op's owner goes away (pause, close, unwatch): the kernel already
    /// handed the buffer out, and a ref nobody will release is a slot lost from
    /// the provided-buffer ring until every recv reports `-ENOBUFS`.
    pub(crate) fn release_ready(&mut self, op: OpId) -> usize {
        let mut released = 0;
        let mut index = 0;
        while index < self.ready.len() {
            if self.ready[index].0 == op {
                let (_, buf) = self.ready.swap_remove(index);
                if let Some(slot) = self.arena(buf.arena).and_then(|a| a.slot_of(buf.offset)) {
                    self.release_slot(buf.arena, slot);
                    released += 1;
                }
            } else {
                index += 1;
            }
        }
        released
    }

    pub(crate) fn release_slot(&mut self, arena: ArenaId, slot: u32) {
        if !self.decrement(arena, slot) {
            return;
        }
        if self.recv_arena() == Some(arena) {
            self.rearm_scratch.push(slot as u16);
        } else if self.udp_recv_arena() == Some(arena) {
            self.udp_rearm_scratch.push(slot as u16);
        }
    }

    /// Drop one ref; true only on the 1 -> 0 transition. A repeat release of an
    /// already-free slot must not queue a second re-arm (that would hand the
    /// same buffer to two recv completions at once).
    fn decrement(&mut self, arena: ArenaId, slot: u32) -> bool {
        match self
            .arena_mut(arena)
            .and_then(|a| a.refs.get_mut(slot as usize))
        {
            Some(r) if *r == 1 => {
                *r = 0;
                true
            }
            Some(r) => {
                *r = r.saturating_sub(1);
                false
            }
            None => false,
        }
    }

    pub(crate) fn arena_base(&self, arena: ArenaId) -> Option<*const u8> {
        self.arena(arena).map(|a| a.mem.as_ptr())
    }

    /// Set up a provided-buffer source in group `bgid` over arena `id`, using the
    /// reactor's preferred (ring-mapped or classic) mechanism. `None` if the
    /// arena is unknown or registration failed.
    pub(crate) fn setup_source(&mut self, id: ArenaId, bgid: u16) -> Option<RecvSource> {
        let prefer = self.prefer_buf_ring;
        let (count, slot, base) = match self.arena(id) {
            Some(a) => (a.count, a.slot, a.mem.as_ptr()),
            None => return None,
        };
        setup_recv(&mut self.ring, count, slot, base, id, bgid, prefer)
    }

    /// One reclamation pass: return every slot freed since the last pass to the
    /// pool in bulk (one tail advance; no syscall on the ring-mapped path), then
    /// pool any returned arena whose last ref just went away and free any arena
    /// whose drop was scheduled. Returns how many slots came back. Called once
    /// per drain, never per-buffer on the hot path.
    pub(crate) fn reclaim(&mut self) -> usize {
        let n = self.rearm();
        self.sweep_pool();
        self.sweep_drops();
        n
    }

    fn rearm(&mut self) -> usize {
        let recv = rearm_source(
            &mut self.ring,
            &mut self.recv,
            &mut self.rearm_scratch,
            &self.arenas,
        );
        let udp = rearm_source(
            &mut self.ring,
            &mut self.udp_recv,
            &mut self.udp_rearm_scratch,
            &self.arenas,
        );
        recv + udp
    }

    /// Free a registered arena once no slot in it is in use. While a slot still
    /// has a live ref the request is remembered and retried each [`reclaim`].
    /// Returns false for the internal recv/statx arenas and unknown ids.
    pub(crate) fn drop_arena(&mut self, id: ArenaId) -> bool {
        if self.is_internal(id) {
            return false;
        }
        let busy = match self.arena(id) {
            None => return false,
            Some(a) => a.refs.iter().any(|&r| r > 0),
        };
        if busy {
            if !self.pending_drop.contains(&id) {
                self.pending_drop.push(id);
            }
            return true;
        }
        self.free_arena(id);
        true
    }

    /// Take an arena of `slot` bytes across `count` slots (rounded up to a power
    /// of two) from the reuse pool, registering a fresh one only when none of a
    /// matching geometry is pooled.
    pub(crate) fn acquire_arena(&mut self, slot: usize, count: usize) -> io::Result<ArenaId> {
        let count = count.next_power_of_two();
        match self
            .pool
            .iter()
            .position(|p| p.slot == slot && p.count == count)
        {
            Some(pos) => Ok(self.pool.swap_remove(pos).id),
            None => self.add_arena(slot, count),
        }
    }

    /// Return an arena to the reuse pool once no slot in it is in use. While a
    /// slot still has a live ref the request is remembered and retried each
    /// [`reclaim`]. Returns false for the internal recv/statx arenas and unknown
    /// ids. The arena's memory is kept; only an over-limit return is freed.
    pub(crate) fn return_arena(&mut self, id: ArenaId) -> bool {
        if self.is_internal(id) {
            return false;
        }
        let busy = match self.arena(id) {
            None => return false,
            Some(a) => a.refs.iter().any(|&r| r > 0),
        };
        if busy {
            if !self.pending_pool.contains(&id) {
                self.pending_pool.push(id);
            }
            return true;
        }
        self.pool_arena(id);
        true
    }

    fn is_internal(&self, id: ArenaId) -> bool {
        id == self.statx_arena || self.recv_arena() == Some(id) || self.udp_recv_arena() == Some(id)
    }

    fn sweep_pool(&mut self) {
        let mut i = 0;
        while i < self.pending_pool.len() {
            let id = self.pending_pool[i];
            let ready = self
                .arena(id)
                .map(|a| a.refs.iter().all(|&r| r == 0))
                .unwrap_or(true);
            if ready {
                self.pending_pool.swap_remove(i);
                self.pool_arena(id);
            } else {
                i += 1;
            }
        }
    }

    fn pool_arena(&mut self, id: ArenaId) {
        if self.pool.iter().any(|p| p.id == id) {
            return;
        }
        let Some(a) = self.arena(id) else {
            return;
        };
        let (slot, count) = (a.slot, a.count);
        let pooled = self
            .pool
            .iter()
            .filter(|p| p.slot == slot && p.count == count)
            .count();
        if pooled >= POOL_LIMIT {
            self.free_arena(id);
            return;
        }
        let bytes = arena_bytes(slot, count);
        self.evict_pool(bytes);
        if pool_bytes(&self.pool) + bytes > POOL_BYTES_MAX {
            self.free_arena(id);
            return;
        }
        self.pool.push(PooledArena { slot, count, id });
    }

    fn evict_pool(&mut self, incoming: usize) {
        while pool_bytes(&self.pool) + incoming > POOL_BYTES_MAX {
            let Some(old) = self.pool.first().map(|p| p.id) else {
                return;
            };
            self.pool.remove(0);
            self.free_arena(old);
        }
    }

    fn sweep_drops(&mut self) {
        let mut i = 0;
        while i < self.pending_drop.len() {
            let id = self.pending_drop[i];
            let ready = self
                .arena(id)
                .map(|a| a.refs.iter().all(|&r| r == 0))
                .unwrap_or(true);
            if ready {
                self.pending_drop.swap_remove(i);
                self.free_arena(id);
            } else {
                i += 1;
            }
        }
    }

    /// Free pooled (idle) arenas past `keep` per geometry so a traffic burst does
    /// not leave its high-water memory resident for the process's life. Pooled
    /// arenas have no owner, so this is safe at any time.
    pub(crate) fn trim_pool(&mut self, keep: usize) -> usize {
        let mut freed = 0;
        let mut kept: Vec<(usize, usize, usize)> = Vec::new();
        let mut index = 0;
        while index < self.pool.len() {
            let (slot, count) = (self.pool[index].slot, self.pool[index].count);
            let seen = match kept.iter_mut().find(|(s, c, _)| *s == slot && *c == count) {
                Some(entry) => {
                    entry.2 += 1;
                    entry.2
                }
                None => {
                    kept.push((slot, count, 1));
                    1
                }
            };
            if seen > keep {
                let id = self.pool.remove(index).id;
                self.free_arena(id);
                freed += 1;
                continue;
            }
            index += 1;
        }
        freed
    }

    pub(crate) fn free_arena(&mut self, id: ArenaId) {
        self.forget_id(id);
        let fixed = self.arena(id).and_then(|a| a.fixed_index);
        self.arenas[id as usize] = None;
        if !self.free_ids.contains(&id) {
            self.free_ids.push(id);
        }
        let Some(idx) = fixed else {
            return;
        };
        let dummy = [dummy_iovec()];
        self.reg_syscalls += 1;
        // SAFETY: `idx` was registered by `add_arena` and no op can reference it
        // (the arena is gone, gated on a zero refcount); swapping it for the
        // static dummy keeps every other fixed-buffer index valid.
        let _ = unsafe {
            self.ring
                .submitter()
                .register_buffers_update(idx as u32, &dummy, None)
        };
    }

    fn forget_id(&mut self, id: ArenaId) {
        self.pool.retain(|p| p.id != id);
        self.pending_pool.retain(|&pending| pending != id);
        self.pending_drop.retain(|&pending| pending != id);
    }

    pub(crate) fn add_arena(&mut self, slot: usize, count: usize) -> io::Result<ArenaId> {
        let count = count.next_power_of_two();
        let len = slot
            .checked_mul(count)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "arena too large"))?;
        let mem = AlignedMem::new(len)?;
        let id = match self.free_ids.pop() {
            Some(id) => id,
            None => {
                self.arenas.push(None);
                (self.arenas.len() - 1) as ArenaId
            }
        };

        // Re-register the whole table as fixed buffers, with the static dummy
        // standing in for dropped tombstones. Every arena keeps index == its id,
        // so an in-flight `*Fixed` op never points at another arena's memory.
        let mut iov: Vec<libc::iovec> = Vec::with_capacity(self.arenas.len());
        for (i, a) in self.arenas.iter().enumerate() {
            iov.push(if i as ArenaId == id {
                mem.iovec()
            } else {
                match a {
                    Some(a) => a.mem.iovec(),
                    None => dummy_iovec(),
                }
            });
        }
        // SAFETY: every iovec points at a live `AlignedMem` (or the static dummy)
        // that outlives the registration (until the ring is unregistered/dropped).
        self.reg_syscalls += 1;
        let registered = unsafe { self.ring.submitter().register_buffers(&iov) }.is_ok();
        let fixed_index = registered.then_some(id as u16);
        if !registered {
            // Keep the table consistent: fall back to non-fixed reads/writes.
            for a in self.arenas.iter_mut().flatten() {
                a.fixed_index = None;
            }
        }

        self.arenas[id as usize] = Some(Arena {
            mem,
            slot,
            count,
            refs: vec![0u32; count],
            fixed_index,
        });
        Ok(id)
    }
}

/// Re-arm a buffer source's freed slots in one pass. Slots freed into
/// `scratch` are handed back to the provided-buffer ring with a single tail
/// advance (no syscall on the ring-mapped path); a source with no arena or an
/// empty scratch clears and returns 0.
fn rearm_source(
    ring: &mut IoUring,
    source: &mut Option<RecvSource>,
    scratch: &mut Vec<u16>,
    arenas: &[Option<Arena>],
) -> usize {
    if scratch.is_empty() {
        return 0;
    }
    let base = source
        .as_ref()
        .and_then(|s| arenas.get(s.arena() as usize).and_then(Option::as_ref))
        .map(|a| a.mem.as_ptr());
    let Some(base) = base else {
        scratch.clear();
        return 0;
    };
    let n = scratch.len();
    if let Some(source) = source.as_mut() {
        let _ = source.rearm(ring, base, scratch);
    }
    scratch.clear();
    n
}

fn pool_bytes(pool: &[PooledArena]) -> usize {
    pool.iter().map(|p| arena_bytes(p.slot, p.count)).sum()
}

fn arena_bytes(slot: usize, count: usize) -> usize {
    slot.saturating_mul(count)
}

/// A registered-buffer placeholder for a dropped arena's fixed-buffer slot, so a
/// drop never shifts the index of any live arena.
fn dummy_iovec() -> libc::iovec {
    static DUMMY: [u8; 1] = [0];
    libc::iovec {
        iov_base: DUMMY.as_ptr() as *mut libc::c_void,
        iov_len: DUMMY.len(),
    }
}
