use std::io;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::parker;
use crate::sqe::lock;
use crate::OpId;

use super::{submit_if_dirty, Reactor, COALESCE_SPINS, COALESCE_YIELDS, PARK_SLICE, WAIT_SLICE};

impl Reactor {
    /// Wake-aware wait for readiness through the configured parker. The loop
    /// awaits this, then calls [`Self::drain`] once. Holds no lock while parked.
    ///
    /// After an edge, the waiter yields a bounded number of times while the
    /// ready queue is still growing, so one JS tick sees the burst the kernel
    /// delivers together instead of one frame per readiness edge. The loop never
    /// sleeps here; a quiet queue exits after the first yield.
    pub async fn wait(&self, timeout: Duration) -> io::Result<()> {
        if self.has_ready() {
            self.coalesce().await;
            return Ok(());
        }
        // With no watcher active the loop thread parks the ring itself: one
        // `io_uring_enter` instead of a driver-thread wake, a futex handoff and a
        // fresh tokio timer per tick. A cross-thread `wake()` still submits a
        // `Nop`, which returns this enter.
        // An awaited op parks through the notification path even when no
        // `wait_watched` caller is active: a drain that retains its completion
        // must be able to wake this waiter.
        if self.watchers.load(Ordering::Acquire) > 0
            || self.interest_live.load(Ordering::Acquire) > 0
        {
            return self.wait_notified(timeout).await;
        }
        // Park in slices so a same-runtime future is never held behind one
        // blocking enter; the deadline still bounds the whole wait, so a quiet
        // wait returns at its deadline exactly as before.
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if self.has_ready() {
                self.settle();
                break;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            // Give the executor a turn before parking the thread: a JS `await`
            // that already has its value resumes in a microtask, and that
            // microtask can queue work (`op_core_wake`) that must be seen before
            // this wait parks for a whole idle timeout.
            tokio::task::yield_now().await;
            if self.has_ready() {
                self.settle();
                break;
            }
            let to_submit = self.pending_submissions();
            match parker::park(self.ring_fd, to_submit, remaining.min(PARK_SLICE)) {
                Ok(_) => {
                    if to_submit > 0 {
                        self.mark_submitted();
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
            if self.has_ready() {
                self.settle();
                break;
            }
        }
        let _ = self.has_ready();
        Ok(())
    }

    /// Let a completion burst land before the tick drains it: one wake should
    /// pick up everything the kernel posted together, because one tick costs far
    /// more than one request. Spin (never yield) while the queue is still
    /// growing, then drain. A quiet queue exits on the first check.
    fn settle(&self) {
        let mut ready = self.ready_len();
        if ready == 0 {
            return;
        }
        for _ in 0..COALESCE_SPINS {
            std::hint::spin_loop();
            let now = self.ready_len();
            if now <= ready {
                break;
            }
            ready = now;
        }
    }

    /// Notification-based wait, used while a watcher owns the parking thread.
    async fn wait_notified(&self, timeout: Duration) -> io::Result<()> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if self.has_ready() {
                self.coalesce().await;
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            let notified = self.ready.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.has_ready() {
                self.coalesce().await;
                return Ok(());
            }
            // The notification is a latency optimisation: with no `wait_watched`
            // caller the driver never parks the ring, so a completion arriving
            // now is only noticed by re-reading the queue.
            let _ = tokio::time::timeout(remaining.min(WAIT_SLICE), notified).await;
        }
    }

    /// Wait until one of `ops` has a completion in `retained`, or `timeout`
    /// passes. Cooperative: awaits the driver's notification or the deadline,
    /// then drains everything that arrived. Completions for other ops are
    /// deferred to the next tick.
    pub async fn wait_watched(&self, ops: &[OpId], timeout: Duration) -> io::Result<()> {
        let deadline = tokio::time::Instant::now() + timeout;
        self.watchers.fetch_add(1, Ordering::AcqRel);
        // The driver parks on the handshake while no watcher is active; this is
        // the edge that wakes it into `enter`.
        self.handshake.wake();
        let result = self.wait_watched_inner(ops, deadline).await;
        if self.watchers.fetch_sub(1, Ordering::AcqRel) == 1 {
            // The driver may be parked in the ring (or waiting for the drain)
            // with no watcher left. A `Nop` returns the enter so it can stand
            // down before the loop thread parks the ring itself.
            self.poke();
            self.handshake.wake();
        }
        result
    }

    async fn wait_watched_inner(
        &self,
        ops: &[OpId],
        deadline: tokio::time::Instant,
    ) -> io::Result<()> {
        loop {
            if self.retained_any(ops) {
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            let notified = self.ready.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.retained_any(ops) {
                return Ok(());
            }
            self.flush_submissions();
            // Bound the wait below the caller's deadline: the notification is a
            // latency optimisation, not the correctness mechanism. A lost edge
            // then costs one slice instead of the caller's whole timeout.
            let _ = tokio::time::timeout(remaining.min(WAIT_SLICE), notified).await;
            self.drain_others();
        }
    }

    fn retained_any(&self, ops: &[OpId]) -> bool {
        lock(&self.inner)
            .retained
            .iter()
            .any(|c| ops.contains(&c.op))
    }

    /// Route completions this waiter is not interested in without a tick.
    fn drain_others(&self) {
        let mut scratch = Vec::new();
        self.drain_fresh(&mut scratch);
        self.defer(scratch);
    }

    /// Let a completion burst land before the tick drains it. One yield is
    /// always taken; further yields happen only while the ready queue grew.
    async fn coalesce(&self) {
        let mut ready = self.ready_len();
        for _ in 0..COALESCE_YIELDS {
            tokio::task::yield_now().await;
            let now = self.ready_len();
            if now <= ready {
                break;
            }
            ready = now;
        }
    }

    fn ready_len(&self) -> usize {
        let mut guard = lock(&self.inner);
        let ready = guard.ring.completion().len();
        ready
    }

    pub(super) fn has_ready(&self) -> bool {
        let mut guard = lock(&self.inner);
        // Flush queued SQEs before deciding there is nothing to do; otherwise we
        // could sleep with work still queued.
        let _ = submit_if_dirty(&mut guard);
        let ready = !guard.ring.completion().is_empty();
        ready
    }
}
