//! Cancellation primitives: [`AbortController`] and [`AbortSignal`].
//!
//! This is the native counterpart of the web `AbortController`/`AbortSignal`
//! pair. It is deliberately one-shot (a signal fires once), cheap to clone, and
//! `Send + Sync`, so a scope can hand one clone to every task and observe a
//! single cascade when the scope ends.
//!
//! Two things can be awaited or observed:
//!
//! * [`AbortSignal::on_abort`] registers a synchronous listener.
//! * [`AbortSignal::aborted`] returns a future that resolves once the signal
//!   fires — this is what makes a task cancellable (`exec::cancellable`).

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

type Listener = Box<dyn FnOnce() + Send + 'static>;

/// Shared state behind a controller/signal pair.
///
/// A single `Arc<AbortInner>` is what makes every clone of a signal observe the
/// same abort. The listener and waiter lists are only ever touched under their
/// own lock, never while another lock is held, so a listener may safely
/// re-enter the signal (for example, a scope's dispose listener).
struct AbortInner {
    aborted: AtomicBool,
    reason: Mutex<Option<String>>,
    /// `(id, listener)` pairs; the id lets a registration remove itself.
    listeners: Mutex<Vec<(u64, Listener)>>,
    /// Wakers for `aborted()` futures that are currently pending.
    waiters: Mutex<Vec<Waker>>,
    next_id: AtomicU64,
}

impl AbortInner {
    fn new() -> Self {
        Self {
            aborted: AtomicBool::new(false),
            reason: Mutex::new(None),
            listeners: Mutex::new(Vec::new()),
            waiters: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Fire once. Idempotent: only the first call runs listeners and wakes
    /// waiters.
    fn fire(&self, reason: Option<String>) {
        if self.aborted.swap(true, Ordering::AcqRel) {
            return;
        }
        *self.reason.lock().unwrap() = reason;

        // Take the lists under their locks, then run/wake outside them. A
        // listener that re-enters the signal (e.g. disposes a scope) must not
        // deadlock on a lock we still hold.
        let listeners = {
            let mut guard = self.listeners.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        let waiters = {
            let mut guard = self.waiters.lock().unwrap();
            std::mem::take(&mut *guard)
        };

        for (_, listener) in listeners {
            listener();
        }
        for waker in waiters {
            waker.wake();
        }
    }
}

/// Creates a signal and can fire it exactly once.
///
/// Cloneable; every clone shares the same underlying signal, so aborting any
/// clone aborts them all.
#[derive(Clone)]
pub struct AbortController {
    inner: Arc<AbortInner>,
}

impl AbortController {
    /// A fresh, unfired controller.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(AbortInner::new()),
        }
    }

    /// The signal this controller drives.
    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            inner: Arc::clone(&self.inner),
        }
    }

    /// Fire the signal with no reason. Idempotent.
    pub fn abort(&self) {
        self.inner.fire(None);
    }

    /// Fire the signal with a human-readable reason. Idempotent — the reason of
    /// the first call wins.
    pub fn abort_with(&self, reason: impl Into<String>) {
        self.inner.fire(Some(reason.into()));
    }

    /// Whether the signal has already fired.
    pub fn is_aborted(&self) -> bool {
        self.inner.aborted.load(Ordering::Acquire)
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for AbortController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AbortController")
            .field("aborted", &self.is_aborted())
            .finish()
    }
}

/// The observable side of an [`AbortController`]. Cheap to clone.
#[derive(Clone)]
pub struct AbortSignal {
    inner: Arc<AbortInner>,
}

impl AbortSignal {
    /// Whether the signal has fired.
    pub fn is_aborted(&self) -> bool {
        self.inner.aborted.load(Ordering::Acquire)
    }

    /// The reason passed to [`AbortController::abort_with`], if any.
    pub fn reason(&self) -> Option<String> {
        self.inner.reason.lock().unwrap().clone()
    }

    /// Register a listener to run when the signal fires.
    ///
    /// If the signal has already fired, `listener` runs immediately and the
    /// returned registration is inactive. Otherwise the listener stays armed
    /// until the signal fires or the registration is dropped.
    pub fn on_abort<F>(&self, listener: F) -> AbortRegistration
    where
        F: FnOnce() + Send + 'static,
    {
        if self.inner.aborted.load(Ordering::Acquire) {
            listener();
            return AbortRegistration {
                inner: Arc::clone(&self.inner),
                id: 0,
                armed: false,
            };
        }

        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut guard = self.inner.listeners.lock().unwrap();
            guard.push((id, Box::new(listener)));
        }

        // Close the window where the signal fired between the check above and
        // the push. If it did, try to take our listener back; if it is gone the
        // fire path already ran it.
        if self.inner.aborted.load(Ordering::Acquire) {
            let taken = {
                let mut guard = self.inner.listeners.lock().unwrap();
                guard
                    .iter()
                    .position(|(listener_id, _)| *listener_id == id)
                    .map(|pos| guard.remove(pos).1)
            };
            if let Some(listener) = taken {
                listener();
            }
            return AbortRegistration {
                inner: Arc::clone(&self.inner),
                id,
                armed: false,
            };
        }

        AbortRegistration {
            inner: Arc::clone(&self.inner),
            id,
            armed: true,
        }
    }

    /// A future that resolves when the signal fires.
    pub fn aborted(&self) -> Aborted {
        Aborted {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl std::fmt::Debug for AbortSignal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AbortSignal")
            .field("aborted", &self.is_aborted())
            .field("reason", &self.reason())
            .finish()
    }
}

/// Keeps an [`AbortSignal::on_abort`] listener registered; dropping it removes
/// the listener if the signal has not fired yet.
pub struct AbortRegistration {
    inner: Arc<AbortInner>,
    id: u64,
    armed: bool,
}

impl std::fmt::Debug for AbortRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AbortRegistration")
            .field("id", &self.id)
            .field("armed", &self.armed)
            .finish()
    }
}

impl AbortRegistration {
    /// Disarm without running: the listener is removed and will never run.
    pub fn cancel(mut self) {
        self.disarm();
    }

    fn disarm(&mut self) {
        if !self.armed {
            return;
        }
        self.armed = false;
        let mut guard = self.inner.listeners.lock().unwrap();
        if let Some(pos) = guard.iter().position(|(id, _)| *id == self.id) {
            let _ = guard.remove(pos);
        }
    }
}

impl Drop for AbortRegistration {
    fn drop(&mut self) {
        self.disarm();
    }
}

/// The future returned by [`AbortSignal::aborted`].
pub struct Aborted {
    inner: Arc<AbortInner>,
}

impl Future for Aborted {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.inner.aborted.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        // Register under the waiters lock and re-check there: if the abort
        // raced us, either we observe it now or `fire` will observe our waker.
        let mut waiters = self.inner.waiters.lock().unwrap();
        if self.inner.aborted.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        waiters.push(cx.waker().clone());
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec::block_on;

    #[test]
    fn abort_fires_listeners_once() {
        let controller = AbortController::new();
        let signal = controller.signal();
        assert!(!signal.is_aborted());

        let hits = Arc::new(Mutex::new(Vec::new()));
        let h = Arc::clone(&hits);
        let _reg = signal.on_abort(move || h.lock().unwrap().push("a"));
        let h = Arc::clone(&hits);
        let _reg2 = signal.on_abort(move || h.lock().unwrap().push("b"));

        controller.abort_with("boom");
        assert!(signal.is_aborted());
        assert_eq!(signal.reason().as_deref(), Some("boom"));
        assert_eq!(&*hits.lock().unwrap(), &["a", "b"]);

        // Second abort is a no-op.
        controller.abort_with("later");
        assert_eq!(signal.reason().as_deref(), Some("boom"));
        assert_eq!(hits.lock().unwrap().len(), 2);
    }

    #[test]
    fn listener_registered_after_abort_runs_immediately() {
        let controller = AbortController::new();
        let signal = controller.signal();
        controller.abort();

        let moved = Arc::new(AtomicBool::new(false));
        let m = Arc::clone(&moved);
        let _reg = signal.on_abort(move || m.store(true, Ordering::SeqCst));
        assert!(moved.load(Ordering::SeqCst));
    }

    #[test]
    fn dropped_registration_unregisters() {
        let controller = AbortController::new();
        let signal = controller.signal();
        let hits = Arc::new(AtomicBool::new(false));
        let h = Arc::clone(&hits);
        let reg = signal.on_abort(move || h.store(true, Ordering::SeqCst));
        drop(reg);
        controller.abort();
        assert!(!hits.load(Ordering::SeqCst));
    }

    #[test]
    fn aborted_future_resolves_on_abort() {
        let controller = AbortController::new();
        let signal = controller.signal();
        let waiter = signal.aborted();
        let c = controller.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(10));
            c.abort();
        });
        block_on(waiter);
        assert!(signal.is_aborted());
    }
}
