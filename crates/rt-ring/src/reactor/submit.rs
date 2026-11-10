use std::io;
use std::sync::atomic::Ordering;

use io_uring::opcode;

use crate::op::build_op;
use crate::sqe::{lock, push, push_and_submit};
use crate::{Completion, Op, OpId};

use super::{reap_fresh, submit_if_dirty, Reactor, WAKE_DATA};

impl Reactor {
    /// Submit an operation.
    pub fn submit(&self, op: Op) -> io::Result<OpId> {
        self.submit_impl(op, false, false)
    }

    /// Submit an operation whose completion the caller will take itself.
    ///
    /// Interest is registered before the SQE is handed to the kernel, so a
    /// completion that lands in the same instant is retained instead of being
    /// routed to a watcher that does not exist yet.
    pub fn submit_watched(&self, op: Op) -> io::Result<OpId> {
        self.submit_impl(op, false, true)
    }

    /// Submit an operation **batched**: the SQE is queued and only flushed to the
    /// kernel at the next [`drain`](Self::drain) or [`wait`](Self::wait), so a tick
    /// that sends many responses costs one `io_uring_enter`, not one per send.
    /// Reserved for the server's transmit path, where a flush always follows
    /// before the loop sleeps.
    pub fn submit_batched(&self, op: Op) -> io::Result<OpId> {
        self.submit_impl(op, true, false)
    }

    fn submit_impl(&self, op: Op, batched: bool, watched: bool) -> io::Result<OpId> {
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;

        let id = inner.slab.alloc();
        let (entry, pending) = match build_op(id, op, inner) {
            Ok(v) => v,
            Err(e) => {
                inner.slab.free(id);
                return Err(e);
            }
        };

        inner.slab.set_pending(id, pending);
        if watched {
            let mut interest = lock(&self.interest);
            interest.insert(id);
            self.interest_live.store(interest.len(), Ordering::Release);
        }
        let pushed = if batched {
            push(&mut inner.ring, &entry)
        } else {
            push_and_submit(&mut inner.ring, &entry)
        };
        if let Err(e) = pushed {
            if watched {
                let mut interest = lock(&self.interest);
                interest.remove(&id);
                self.interest_live.store(interest.len(), Ordering::Release);
            }
            if let Some(pending) = inner.slab.take_pending(id) {
                pending.release(inner);
            }
            inner.slab.free(id);
            return Err(e);
        }
        if batched {
            inner.sq_dirty = true;
            let watched = self.watchers.load(Ordering::Acquire) > 0;
            drop(guard);
            // A batched SQE is only flushed by the next `drain`/`wait`. The loop
            // thread submits whatever is queued when it parks (`Reactor::wait`
            // passes the count to `io_uring_enter`), so only a waiter living in
            // the driver thread needs this `Nop`: it parks with a zero submit
            // count, so waking it is what flushes the SQE.
            if watched {
                self.wake();
            }
        }
        Ok(id)
    }

    /// Wake a loop parked in [`wait`](Self::wait). A JS continuation that queues
    /// work no ring completion will signal (a settled handler's response) calls
    /// this so the next tick flushes it instead of sleeping out the idle timer.
    pub fn wake(&self) {
        self.poke();
    }

    /// How many SQEs are queued but not yet handed to the kernel. The parking
    /// enter submits them, so a tick that queues sends costs one syscall for
    /// both the submit and the wait.
    pub(super) fn pending_submissions(&self) -> u32 {
        let mut guard = lock(&self.inner);
        let inner = &mut *guard;
        if !inner.sq_dirty {
            return 0;
        }
        let mut sq = inner.ring.submission();
        sq.sync();
        sq.len() as u32
    }

    /// Record that the last enter handed every queued SQE to the kernel.
    pub(super) fn mark_submitted(&self) {
        lock(&self.inner).sq_dirty = false;
    }

    /// Flush any queued SQE, for a waiter that is about to block outside
    /// [`wait`](Self::wait) (the watcher path parks with a zero submit count).
    pub(super) fn flush_submissions(&self) {
        let mut guard = lock(&self.inner);
        let _ = submit_if_dirty(&mut guard);
    }

    /// Make a native-parked `io_uring_enter` return: submit one `Nop` so its
    /// `min_complete=1` is satisfied. The `AtomicBool` coalesces a burst of
    /// wakes into one `Nop`; a parked waiter that races the store either sees the
    /// flag before entering or is woken by the completion.
    pub(super) fn poke(&self) {
        if self.wake_pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut guard = lock(&self.inner);
        let entry = opcode::Nop::new().build().user_data(WAKE_DATA);
        let submitted = push_and_submit(&mut guard.ring, &entry).is_ok();
        if submitted {
            guard.sq_dirty = false;
        }
        drop(guard);
        if !submitted {
            // Let a later wake try again instead of coalescing into nothing.
            self.wake_pending.store(false, Ordering::Release);
        }
    }

    /// Route this tick's completions: deferred work first, then everything the
    /// kernel has ready. A completion for a watched op is moved to `retained`
    /// and its watcher woken; everything else is returned in `out` for the
    /// watcher tables. Never blocks.
    pub fn drain(&self, out: &mut Vec<Completion>) -> usize {
        self.collect(out, true)
    }

    /// Like [`drain`](Self::drain) but does not take the deferred queue. Used by
    /// a waiter that had to drive the queue itself: it hands the non-watched
    /// completions back with [`defer`](Self::defer) instead of routing them.
    pub fn drain_fresh(&self, out: &mut Vec<Completion>) -> usize {
        self.collect(out, false)
    }

    fn collect(&self, out: &mut Vec<Completion>, take_deferred: bool) -> usize {
        let mut guard = lock(&self.inner);
        if take_deferred {
            out.append(&mut guard.deferred);
        }
        let reaped = reap_fresh(&mut guard, out);
        self.completions.fetch_add(reaped as u64, Ordering::Relaxed);
        let mut retained_any = false;
        {
            if self.interest_live.load(Ordering::Acquire) > 0 {
                let interest = lock(&self.interest);
                let mut index = 0;
                while index < out.len() {
                    if interest.contains(&out[index].op) {
                        let completion = out.swap_remove(index);
                        guard.retained.push(completion);
                        retained_any = true;
                    } else {
                        index += 1;
                    }
                }
            }
        }
        let drained = guard.ring.completion().is_empty();
        drop(guard);
        if retained_any {
            self.ready.notify_one();
        }
        if drained {
            // Only a parked driver waits for the drain, and it only parks while a
            // watcher is active. Skipping the advance when none is keeps an idle
            // driver asleep instead of waking it once per tick.
            if self.watchers.load(Ordering::Acquire) > 0 {
                self.handshake.advance();
            }
        }
        // A drain re-arms cross-thread wakes: `poke` coalesces a burst into one
        // `Nop`, and the next burst must be allowed a new one.
        self.wake_pending.store(false, Ordering::Release);
        out.len()
    }
}
