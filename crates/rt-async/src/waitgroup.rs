//! [`WaitGroup`] — Go's `sync.WaitGroup`, in async form.
//!
//! `add` raises the counter, `done` lowers it, and [`WaitGroup::wait`] is a
//! `Future` that resolves once the counter reaches zero. Multiple waiters may
//! be pending at once, and `add` may raise the counter again between wakeups
//! (the future simply re-registers), matching Go's semantics that the counter
//! must not go negative.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

struct State {
    count: usize,
    waiters: Vec<Waker>,
}

/// A counter with an awaitable zero point. Cloneable; clones share one counter.
#[derive(Clone)]
pub struct WaitGroup {
    inner: Arc<Mutex<State>>,
}

impl WaitGroup {
    /// A group with a zero counter.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(State {
                count: 0,
                waiters: Vec::new(),
            })),
        }
    }

    /// Raise the counter by `n`. Use before spawning work, per Go's rule.
    pub fn add(&self, n: usize) {
        let mut state = self.inner.lock().unwrap();
        state.count += n;
    }

    /// Lower the counter by one.
    ///
    /// # Panics
    ///
    /// Panics if the counter is already zero — a `done` without a matching
    /// `add`, exactly as Go panics.
    pub fn done(&self) {
        self.add_done();
    }

    /// The counter's current value. Primarily for tests and diagnostics.
    pub fn count(&self) -> usize {
        self.inner.lock().unwrap().count
    }

    fn add_done(&self) {
        let waiters = {
            let mut state = self.inner.lock().unwrap();
            assert!(
                state.count > 0,
                "rt-async: WaitGroup::done called with a zero counter"
            );
            state.count -= 1;
            if state.count == 0 {
                std::mem::take(&mut state.waiters)
            } else {
                Vec::new()
            }
        };
        for waker in waiters {
            waker.wake();
        }
    }

    /// A future that resolves when the counter next reaches zero. Resolves
    /// immediately if it is already zero.
    pub fn wait(&self) -> Wait {
        Wait {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl Default for WaitGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for WaitGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaitGroup")
            .field("count", &self.count())
            .finish()
    }
}

/// The future returned by [`WaitGroup::wait`].
pub struct Wait {
    inner: Arc<Mutex<State>>,
}

impl Future for Wait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut state = self.inner.lock().unwrap();
        if state.count == 0 {
            return Poll::Ready(());
        }
        state.waiters.push(cx.waker().clone());
        Poll::Pending
    }
}

/// Guard helper: `add(1)` on construction, `done()` on drop. Useful for
/// scoped work where an early return must still decrement.
pub struct WaitGroupGuard {
    group: WaitGroup,
}

impl WaitGroupGuard {
    /// `add(n)` and return a guard that `done`s once on drop.
    pub fn new(group: WaitGroup, n: usize) -> Self {
        group.add(n);
        Self { group }
    }
}

impl Drop for WaitGroupGuard {
    fn drop(&mut self) {
        self.group.done();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::block_on;
    use std::time::Duration;

    #[test]
    fn wait_is_immediate_when_count_is_zero() {
        let wg = WaitGroup::new();
        assert_eq!(wg.count(), 0);
        block_on(wg.wait());
        assert_eq!(wg.count(), 0);
    }

    #[test]
    fn wait_blocks_until_done() {
        let wg = WaitGroup::new();
        wg.add(3);

        // Worker threads `done` the group over time.
        for _ in 0..3 {
            let wg = wg.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(5));
                wg.done();
            });
        }

        block_on(wg.wait());
        assert_eq!(wg.count(), 0);
    }

    #[test]
    fn add_after_wakeup_keeps_waiting() {
        let wg = WaitGroup::new();
        wg.add(1);
        let w2 = wg.clone();
        let adder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            // Before the first done, schedule more work.
            w2.add(1);
            w2.done();
            std::thread::sleep(Duration::from_millis(5));
            w2.done();
        });
        block_on(wg.wait());
        adder.join().unwrap();
        assert_eq!(wg.count(), 0);
    }

    #[test]
    fn guard_dones_on_drop() {
        let wg = WaitGroup::new();
        {
            let _guard = WaitGroupGuard::new(wg.clone(), 1);
            assert_eq!(wg.count(), 1);
        }
        assert_eq!(wg.count(), 0);
    }

    #[test]
    #[should_panic(expected = "zero counter")]
    fn done_without_add_panics() {
        WaitGroup::new().done();
    }
}
