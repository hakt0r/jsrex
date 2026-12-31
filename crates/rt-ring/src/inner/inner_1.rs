use super::*;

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

    pub(crate) fn fd_recv_arena(&self) -> Option<ArenaId> {
        self.fd_recv.as_ref().map(|r| r.arena())
    }

    /// Close every descriptor a `RecvMsgFd` op delivered but its owner never
    /// took (unwatch/close), so descriptors cannot leak past their op.
    pub(crate) fn release_fds(&mut self, op: OpId) -> usize {
        let before = self.ready_fds.len();
        self.ready_fds.retain(|(id, _)| *id != op);
        self.ready_creds.retain(|(id, _)| *id != op);
        before - self.ready_fds.len()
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
        } else if self.fd_recv_arena() == Some(arena) {
            self.fd_rearm_scratch.push(slot as u16);
        }
    }

    /// Drop one ref; true only on the 1 -> 0 transition. A repeat release of an
    /// already-free slot must not queue a second re-arm (that would hand the
    /// same buffer to two recv completions at once).
    pub(crate) fn decrement(&mut self, arena: ArenaId, slot: u32) -> bool {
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

    pub(crate) fn rearm(&mut self) -> usize {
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
        let fd = rearm_source(
            &mut self.ring,
            &mut self.fd_recv,
            &mut self.fd_rearm_scratch,
            &self.arenas,
        );
        recv + udp + fd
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

    pub(crate) fn is_internal(&self, id: ArenaId) -> bool {
        id == self.statx_arena
            || self.recv_arena() == Some(id)
            || self.udp_recv_arena() == Some(id)
            || self.fd_recv_arena() == Some(id)
    }

    pub(crate) fn sweep_pool(&mut self) {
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

    pub(crate) fn pool_arena(&mut self, id: ArenaId) {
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

    pub(crate) fn evict_pool(&mut self, incoming: usize) {
        while pool_bytes(&self.pool) + incoming > POOL_BYTES_MAX {
            let Some(old) = self.pool.first().map(|p| p.id) else {
                return;
            };
            self.pool.remove(0);
            self.free_arena(old);
        }
    }

    pub(crate) fn sweep_drops(&mut self) {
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

    pub(crate) fn forget_id(&mut self, id: ArenaId) {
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
