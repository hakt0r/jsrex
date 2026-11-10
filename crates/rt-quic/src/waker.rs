//! A tick waker for the sans-I/O h3 driver (mirrors `rt-http`'s `TickWaker`).
//!
//! `h3` is an async state machine with no executor. We store its connection as a
//! pinned future and poll it once per tick. The waker this future sees only flips
//! a `dirty` flag — the tick loop is the scheduler — so waking cannot spin.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Wake, Waker};

#[derive(Clone)]
pub(crate) struct TickWaker {
    dirty: Arc<AtomicBool>,
}

impl Wake for TickWaker {
    fn wake(self: Arc<Self>) {
        self.mark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.mark();
    }
}

impl TickWaker {
    pub(crate) fn new() -> Self {
        Self {
            dirty: Arc::new(AtomicBool::new(true)),
        }
    }

    pub(crate) fn waker(&self) -> Waker {
        Waker::from(Arc::new(self.clone()))
    }

    /// Take (and clear) the dirty flag: whether the task must be polled this tick.
    pub(crate) fn take_dirty(&self) -> bool {
        self.dirty.swap(false, Ordering::SeqCst)
    }

    pub(crate) fn mark(&self) {
        self.dirty.store(true, Ordering::SeqCst);
    }
}
