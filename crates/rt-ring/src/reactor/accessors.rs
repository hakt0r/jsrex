use std::io;
use std::os::unix::io::RawFd;
use std::sync::atomic::Ordering;

use crate::sqe::lock;
use crate::{ArenaId, Completion, OpId};

use super::Reactor;

impl Reactor {
    /// Like [`take_refs`](Self::take_refs), but pairs each payload ref with the
    /// descriptors its `RecvMsgFd` completion carried (possibly empty). Refs and
    /// descriptors are drained in the same order the kernel produced them.
    pub fn take_refs_fds(
        &self,
        id: OpId,
    ) -> Vec<(crate::BufRef, Vec<std::os::unix::io::OwnedFd>)> {
        self.take_refs_fds_creds(id)
            .into_iter()
            .map(|(buf, fds, _)| (buf, fds))
            .collect()
    }

    /// Like [`take_refs_fds`](Self::take_refs_fds), also returning the Unix
    /// credentials a `RecvMsgFd` completion carried (when `SO_PASSCRED` was set),
    /// paired in the same arrival order.
    pub fn take_refs_fds_creds(
        &self,
        id: OpId,
    ) -> Vec<(
        crate::BufRef,
        Vec<std::os::unix::io::OwnedFd>,
        Option<crate::Ucred>,
    )> {
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        let mut refs = Vec::new();
        while let Some(index) = inner.ready.iter().position(|(op, _)| *op == id) {
            refs.push(inner.ready.remove(index).1);
        }
        let mut fd_entries = Vec::new();
        while let Some(index) = inner.ready_fds.iter().position(|(op, _)| *op == id) {
            fd_entries.push(inner.ready_fds.remove(index).1);
        }
        let mut cred_entries = Vec::new();
        while let Some(index) = inner.ready_creds.iter().position(|(op, _)| *op == id) {
            cred_entries.push(inner.ready_creds.remove(index).1);
        }
        let mut out = Vec::with_capacity(refs.len());
        let mut fd_iter = fd_entries.into_iter();
        let mut cred_iter = cred_entries.into_iter();
        for buf in refs {
            let fds = fd_iter.next().unwrap_or_default();
            let cred = cred_iter.next().flatten();
            out.push((buf, fds, cred));
        }
        out
    }

    /// Watch `op` outside the routing tables. Idempotent; safe across a
    /// multishot re-arm. Its completions are parked in `retained` for the owner.
    pub fn watch_op(&self, op: OpId) {
        let mut interest = lock(&self.interest);
        interest.insert(op);
        self.interest_live.store(interest.len(), Ordering::Release);
    }

    /// Stop watching an op and give back everything it left behind. A reaped
    /// completion may already have delivered a payload ref; dropping it here
    /// without releasing the slot leaks that slot from the provided-buffer ring
    /// permanently, because only `take_refs`/`release` decrement the arena.
    pub fn unwatch_op(&self, op: OpId) {
        {
            let mut interest = lock(&self.interest);
            interest.remove(&op);
            self.interest_live.store(interest.len(), Ordering::Release);
        }
        let mut guard = lock(&self.inner);
        guard.release_ready(op);
        guard.release_fds(op);
        guard.retained.retain(|c| c.op != op);
    }

    /// Take one watched completion for `op`, if a drain has produced one.
    pub fn take_completion(&self, op: OpId) -> Option<Completion> {
        let mut guard = lock(&self.inner);
        let index = guard.retained.iter().position(|c| c.op == op)?;
        Some(guard.retained.swap_remove(index))
    }

    /// Hand completions that nobody routed yet to the next tick.
    pub fn defer(&self, completions: Vec<Completion>) {
        if !completions.is_empty() {
            lock(&self.inner).deferred.extend(completions);
        }
    }
    /// Whether the ring has a completion ready to drain.
    ///
    /// A caller with another readiness source (the message bus) uses this to
    /// decide whether to return to its tick instead of waiting again.
    pub fn is_ready(&self) -> bool {
        self.has_ready()
    }

    /// Number of ops currently watched outside the routing tables.
    pub fn watched_ops(&self) -> usize {
        lock(&self.interest).len()
    }

    /// Completions parked for watched ops but not yet taken by their watcher.
    pub fn retained_completions(&self) -> usize {
        lock(&self.inner).retained.len()
    }

    /// Payload refs delivered to ops whose owner has not taken them yet. This is
    /// the leak gauge for the provided-buffer ring: a count that only grows means
    /// slots are being lost and recv is heading for `-ENOBUFS`.
    pub fn ready_refs(&self) -> usize {
        lock(&self.inner).ready.len()
    }

    /// The raw ring file descriptor.
    pub fn raw_fd(&self) -> RawFd {
        self.ring_fd
    }

    /// Number of submitted ops still awaiting completion.
    pub fn in_flight(&self) -> usize {
        lock(&self.inner).slab.live
    }

    /// Total completions reaped since creation. Used to tell a quiet reactor
    /// from one whose persistent multishot ops merely keep `in_flight` positive.
    pub fn completions(&self) -> u64 {
        self.completions.load(Ordering::Relaxed)
    }

    /// Whether recv uses the fast ring-mapped provided buffer ring (as opposed
    /// to the classic fallback). `None` if recv is unavailable.
    pub fn recv_uses_buf_ring(&self) -> Option<bool> {
        let guard = lock(&self.inner);
        guard.recv.as_ref().map(|r| !r.is_classic())
    }

    /// The arena the provided-buffer receive ring draws from, if recv is set up.
    pub fn recv_arena(&self) -> Option<ArenaId> {
        lock(&self.inner).recv_arena()
    }

    /// Register `fds` as the fixed-file table. Submit [`FdRef::Fixed`] to use
    /// them without a per-op fd lookup.
    pub fn register_files(&self, fds: &[RawFd]) -> io::Result<()> {
        let guard = lock(&self.inner);
        guard.ring.submitter().register_files(fds)
    }

    /// Update entries in the fixed-file table. Returns how many were updated.
    pub fn register_files_update(&self, offset: u32, fds: &[RawFd]) -> io::Result<usize> {
        let guard = lock(&self.inner);
        guard.ring.submitter().register_files_update(offset, fds)
    }

    /// Drop the fixed-file table.
    pub fn unregister_files(&self) -> io::Result<()> {
        let guard = lock(&self.inner);
        guard.ring.submitter().unregister_files()
    }
}
