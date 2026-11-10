//! A one-way graceful-shutdown signal for the h3 connection tasks.
//!
//! The task is a stored future polled once per tick, so this is not a channel:
//! it records the request and wakes the task's `TickWaker` so the next poll sees
//! it. Once triggered it stays triggered.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::task::Waker;

#[derive(Clone)]
pub(crate) struct Shutdown {
    inner: Rc<ShutdownInner>,
}

struct ShutdownInner {
    triggered: Cell<bool>,
    waker: RefCell<Option<Waker>>,
}

impl Shutdown {
    pub(crate) fn new() -> Self {
        Self {
            inner: Rc::new(ShutdownInner {
                triggered: Cell::new(false),
                waker: RefCell::new(None),
            }),
        }
    }

    pub(crate) fn trigger(&self) {
        self.inner.triggered.set(true);
        let waker = self.inner.waker.borrow_mut().take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(crate) fn triggered(&self) -> bool {
        self.inner.triggered.get()
    }

    /// Keep the task's waker so `trigger` can wake a pending `accept`.
    pub(crate) fn register(&self, waker: &Waker) {
        let mut slot = self.inner.waker.borrow_mut();
        match slot.as_ref() {
            Some(existing) if existing.will_wake(waker) => {}
            _ => *slot = Some(waker.clone()),
        }
    }
}
