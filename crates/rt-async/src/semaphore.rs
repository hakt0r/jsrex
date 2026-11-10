//! [`Semaphore`] — a weighted, FIFO, cancellable counting semaphore.
//!
//! Acquisitions are fair: waiting requests are served in the order they were
//! enqueued, and a request that does not fit at the head holds the queue (so a
//! large `acquire` cannot be starved by a stream of small ones). Acquisition is
//! cancellable — dropping the [`Acquire`] future before it is granted removes
//! the request and wakes the queue.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

struct Waiter {
    seq: u64,
    want: usize,
    granted: bool,
    waker: Option<Waker>,
}

struct State {
    permits: usize,
    waiters: VecDeque<Waiter>,
}

/// A weighted counting semaphore. Cloneable; clones share one permit pool.
#[derive(Clone)]
pub struct Semaphore {
    inner: Arc<Mutex<State>>,
}

impl Semaphore {
    /// Create a semaphore holding `permits` permits.
    pub fn new(permits: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(State {
                permits,
                waiters: VecDeque::new(),
            })),
        }
    }

    /// Permits currently free. Does not account for permits already reserved by
    /// granted-but-unpolled waiters.
    pub fn available(&self) -> usize {
        self.inner.lock().unwrap().permits
    }

    /// Non-blocking: take `n` permits if the pool is free and no one is queued,
    /// else `None`. Returning `None` while others wait keeps the queue fair.
    pub fn try_acquire(&self, n: usize) -> Option<Permit> {
        let mut state = self.inner.lock().unwrap();
        if state.waiters.is_empty() && state.permits >= n {
            state.permits -= n;
            drop(state);
            Some(Permit {
                sem: Arc::clone(&self.inner),
                weight: n,
            })
        } else {
            None
        }
    }

    /// Take `n` permits, waiting (in FIFO order) until they are available.
    ///
    /// The returned future yields a [`Permit`]; dropping the permit releases the
    /// `n` permits. Dropping the future before it is granted cancels the request.
    pub fn acquire(&self, n: usize) -> Acquire {
        let seq = {
            let mut state = self.inner.lock().unwrap();
            let seq = state.waiters.back().map(|w| w.seq + 1).unwrap_or(1);
            state.waiters.push_back(Waiter {
                seq,
                want: n,
                granted: false,
                waker: None,
            });
            pump(&mut state);
            seq
        };
        Acquire {
            sem: Arc::clone(&self.inner),
            seq,
            want: n,
            granted: false,
            consumed: false,
        }
    }

    /// Release `n` permits and wake any waiters that now fit.
    pub fn release(&self, n: usize) {
        let mut state = self.inner.lock().unwrap();
        state.permits += n;
        pump(&mut state);
    }
}

impl std::fmt::Debug for Semaphore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.inner.lock().unwrap();
        f.debug_struct("Semaphore")
            .field("permits", &state.permits)
            .field("waiting", &state.waiters.len())
            .finish()
    }
}

/// Grant as many queued requests, front-first, as the free permits allow.
///
/// Granted waiters stay in the queue until their future is polled (they hold a
/// reservation); `pump` skips over them so it can grant further requests behind
/// them without violating FIFO.
fn pump(state: &mut State) {
    let mut granted = Vec::new();
    for waiter in state.waiters.iter_mut() {
        if waiter.granted {
            continue;
        }
        if waiter.want <= state.permits {
            state.permits -= waiter.want;
            waiter.granted = true;
            if let Some(waker) = waiter.waker.take() {
                granted.push(waker);
            }
        } else {
            break;
        }
    }
    for waker in granted {
        waker.wake();
    }
}

/// The future returned by [`Semaphore::acquire`].
pub struct Acquire {
    sem: Arc<Mutex<State>>,
    seq: u64,
    want: usize,
    granted: bool,
    consumed: bool,
}

impl Future for Acquire {
    type Output = Permit;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Permit> {
        let this = &mut *self;
        let mut state = this.sem.lock().unwrap();
        let pos = state.waiters.iter().position(|w| w.seq == this.seq);

        match pos {
            Some(pos) => {
                if state.waiters[pos].granted {
                    let _ = state.waiters.remove(pos);
                    this.consumed = true;
                    Poll::Ready(Permit {
                        sem: Arc::clone(&this.sem),
                        weight: this.want,
                    })
                } else {
                    state.waiters[pos].waker = Some(cx.waker().clone());
                    Poll::Pending
                }
            }
            // Not queued and not consumed: this only happens if the entry was
            // removed without a poll, which our Drop does together with setting
            // `consumed`. Treat it as still pending defensively.
            None => Poll::Pending,
        }
    }
}

impl Drop for Acquire {
    fn drop(&mut self) {
        if self.consumed {
            return;
        }
        let mut state = self.sem.lock().unwrap();
        let removed = state
            .waiters
            .iter()
            .position(|w| w.seq == self.seq)
            // `VecDeque::remove` yields `Option<Waiter>`.
            .map(|pos| state.waiters.remove(pos).expect("waiter present"));
        if removed.map(|w| w.granted).unwrap_or(false) || self.granted {
            state.permits += self.want;
        }
        pump(&mut state);
    }
}

/// Held permits. Dropping the permit returns its weight to the semaphore.
pub struct Permit {
    sem: Arc<Mutex<State>>,
    weight: usize,
}

impl Permit {
    /// The number of permits this hold represents.
    pub fn weight(&self) -> usize {
        self.weight
    }

    /// Release the permits explicitly (equivalent to dropping the permit).
    pub fn release(self) {
        drop(self);
    }

    /// Leak the permits: never return them to the semaphore. Use only when the
    /// resource is truly gone (for example, a worker thread that died holding
    /// it) so the semaphore is not over-credited.
    pub fn forget(self) {
        std::mem::forget(self);
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.sem.lock().unwrap();
        state.permits += self.weight;
        pump(&mut state);
    }
}

impl std::fmt::Debug for Permit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Permit")
            .field("weight", &self.weight)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::block_on;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn bounds_concurrency_to_the_permit_count() {
        let sem = Semaphore::new(2);
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let workers: Vec<_> = (0..8)
            .map(|_| {
                let sem = sem.clone();
                let live = Arc::clone(&live);
                let peak = Arc::clone(&peak);
                std::thread::spawn(move || {
                    let permit = block_on(sem.acquire(1));
                    let now = live.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                    live.fetch_sub(1, Ordering::SeqCst);
                    drop(permit);
                })
            })
            .collect();

        for w in workers {
            w.join().unwrap();
        }
        assert!(
            peak.load(Ordering::SeqCst) <= 2,
            "concurrency must not exceed the permits"
        );
    }

    #[test]
    fn try_acquire_and_release() {
        let sem = Semaphore::new(2);
        let a = sem.try_acquire(2).expect("two permits free");
        assert_eq!(sem.available(), 0);
        assert!(sem.try_acquire(1).is_none());
        drop(a);
        assert_eq!(sem.available(), 2);
    }

    #[test]
    fn weighted_and_fifo() {
        let sem = Semaphore::new(3);
        let big = sem.acquire(3);
        assert_eq!(sem.available(), 0, "the grant reserved all three");

        let big_permit = block_on(big);
        assert_eq!(big_permit.weight(), 3);

        // While the big hold is outstanding nothing else is granted, even a
        // request that would fit in a fresh pool.
        let small = sem.acquire(1);
        assert_eq!(sem.available(), 0);

        // Releasing the big hold lets the queued small request through.
        drop(big_permit);
        let small_permit = block_on(small);
        assert_eq!(small_permit.weight(), 1);

        drop(small_permit);
        assert_eq!(sem.available(), 3);
    }

    #[test]
    fn dropping_a_pending_acquire_cancels_it() {
        let sem = Semaphore::new(0);
        let pending = sem.acquire(1);
        drop(pending);

        // The cancelled request left no reservation.
        sem.release(1);
        assert_eq!(sem.available(), 1);
        assert!(sem.try_acquire(1).is_some());
    }

    #[test]
    fn granted_but_dropped_releases_permits() {
        let sem = Semaphore::new(1);
        // `acquire` grants immediately when the pool is free, so this future
        // holds a reservation before it is ever polled. Dropping it must return
        // that reservation to the pool rather than leak it.
        let acquire = sem.acquire(1);
        assert_eq!(sem.available(), 0, "the grant reserved the permit");
        drop(acquire);
        assert_eq!(sem.available(), 1, "a dropped grant returns its permits");
    }
}
