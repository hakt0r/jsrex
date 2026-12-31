//! Per-reactor arena pooling and the dedicated UDP receive group.
//!
//! A per-request fetch/server arena used to be registered and then dropped via
//! `register_buffers`/`register_buffers_update`, a syscall per request. The pool
//! keeps a returned arena of a given geometry and hands it back out, so
//! steady-state traffic does **no** registration syscall and the arena count
//! stays flat (CONTRACTS §7 — the bytes still land in registered memory as
//! [`BufRef`](crate::BufRef) views; nothing is copied).

use std::io;

use crate::inner::Inner;
use crate::reactor::Reactor;
use crate::sqe::lock;
use crate::{ArenaId, FD_RECV_BUF_GROUP, UDP_RECV_BUF_GROUP};

impl Reactor {
    /// Ensure a dedicated `RecvMsg` (UDP) buffer group exists on this reactor,
    /// backed by an arena of `count` slots of `slot` bytes. Idempotent: the first
    /// bind creates it, every later bind reuses it. Unlike
    /// [`register_arena`](Self::register_arena) it never claims the shared TCP
    /// recv source, so a slot sized for a full datagram does not grow the TCP
    /// pool (`RECV_SLOT × RECV_COUNT`).
    pub fn ensure_udp_recv_arena(&self, slot: usize, count: usize) -> io::Result<ArenaId> {
        if slot == 0 || count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "arena slot and count must be non-zero",
            ));
        }
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        if let Some(r) = inner.udp_recv.as_ref() {
            return Ok(r.arena());
        }
        let id = inner.add_arena(slot, count)?;
        arm_udp_source(inner, id)
    }

    /// Ensure a dedicated `RecvMsgFd` (fd-passing stream) buffer group exists on
    /// this reactor, backed by an arena of `count` slots of `slot` bytes.
    /// Idempotent, and separate from the TCP and UDP groups.
    pub fn ensure_fd_recv_arena(&self, slot: usize, count: usize) -> io::Result<ArenaId> {
        if slot == 0 || count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "arena slot and count must be non-zero",
            ));
        }
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        if let Some(r) = inner.fd_recv.as_ref() {
            return Ok(r.arena());
        }
        let id = inner.add_arena(slot, count)?;
        arm_fd_source(inner, id)
    }

    /// The number of live (registered, not dropped) arenas. Tombstoned ids left
    /// by [`drop_arena`](Self::drop_arena) are not counted.
    pub fn arena_count(&self) -> usize {
        lock(&self.inner)
            .arenas
            .iter()
            .filter(|a| a.is_some())
            .count()
    }

    /// Free pooled (idle) arenas past `keep` per geometry, returning their memory
    /// to the OS. Returns how many were freed.
    pub fn trim_pool(&self, keep: usize) -> usize {
        lock(&self.inner).trim_pool(keep)
    }

    /// External (JS-owned buffer) registrations still held: `(count, bytes)`.
    /// A body-sized rise here is a body the send path never released, as opposed
    /// to one the JS heap is still holding.
    pub fn external_stats(&self) -> (usize, usize) {
        let guard = lock(&self.inner);
        (guard.ext.len(), guard.ext.values().map(|e| e.len).sum())
    }

    /// Live arenas grouped as `(slot, count, arenas)` with the largest group
    /// first. A group that grows names the code that acquired without returning:
    /// the geometry is the pool key, so recv, plaintext and transmit are
    /// distinguishable at a glance.
    pub fn arena_shapes(&self) -> Vec<(usize, usize, usize)> {
        let guard = lock(&self.inner);
        let mut shapes: Vec<(usize, usize, usize)> = Vec::new();
        for arena in guard.arenas.iter().flatten() {
            match shapes
                .iter_mut()
                .find(|(slot, count, _)| *slot == arena.slot && *count == arena.count)
            {
                Some(entry) => entry.2 += 1,
                None => shapes.push((arena.slot, arena.count, 1)),
            }
        }
        shapes.sort_unstable_by(|left, right| right.2.cmp(&left.2));
        shapes
    }

    /// Take an arena of `count` slots of `slot` bytes from the reuse pool,
    /// registering one only if none of that geometry is pooled. Pair with
    /// [`return_arena`](Self::return_arena) to avoid per-request registration
    /// syscalls under steady-state traffic.
    pub fn acquire_arena(&self, slot: usize, count: usize) -> io::Result<ArenaId> {
        lock(&self.inner).acquire_arena(slot, count)
    }

    /// Return an arena to the reuse pool so a later [`acquire_arena`] of the same
    /// geometry reuses it with no registration syscall. Pair with
    /// [`acquire_arena`](Self::acquire_arena).
    pub fn return_arena(&self, id: ArenaId) -> bool {
        lock(&self.inner).return_arena(id)
    }

    /// Count of `register_buffers`/`register_buffers_update` syscalls issued over
    /// this reactor's life — the steady-state registration churn a pool removes.
    pub fn registration_syscalls(&self) -> u64 {
        lock(&self.inner).reg_syscalls
    }
}

fn arm_udp_source(inner: &mut Inner, id: ArenaId) -> io::Result<ArenaId> {
    match inner.setup_source(id, UDP_RECV_BUF_GROUP) {
        Some(source) => {
            inner.udp_recv = Some(source);
            Ok(id)
        }
        None => {
            inner.free_arena(id);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "could not register the UDP receive buffer group",
            ))
        }
    }
}

fn arm_fd_source(inner: &mut Inner, id: ArenaId) -> io::Result<ArenaId> {
    match inner.setup_source(id, FD_RECV_BUF_GROUP) {
        Some(source) => {
            inner.fd_recv = Some(source);
            Ok(id)
        }
        None => {
            inner.free_arena(id);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "could not register the fd-passing receive buffer group",
            ))
        }
    }
}
