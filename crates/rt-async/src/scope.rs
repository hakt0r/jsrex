//! [`Scope`] — structured concurrency tied to an [`AbortSignal`].
//!
//! Every task, timer, watcher or child scope belongs to exactly one scope. When
//! a scope ends it tears its contents down as a cascade: it aborts its own
//! signal (so anything racing that signal via [`cancellable`](crate::cancellable)
//! stops), then runs its registered disposables last-in-first-out. Ending a
//! scope can therefore never leak the things it owns.
//!
//! A scope is *linked* to a parent signal: when the parent aborts, the scope
//! disposes. A child scope created with [`Scope::child`] is linked to its
//! parent the same way, so disposal cascades down the tree.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use crate::abort::{AbortController, AbortRegistration, AbortSignal};

/// A unit of deferred teardown: `Box<dyn FnOnce() + Send>`.
pub type Disposable = Box<dyn FnOnce() + Send + 'static>;

/// Handle to a tracked disposable, for [`Scope::untrack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisposableId(u64);

struct ScopeInner {
    /// The scope's own signal. Aborts when the scope disposes.
    signal: AbortSignal,
    /// Fires the signal on dispose.
    controller: AbortController,
    disposed: AtomicBool,
    /// Tracked disposables, a LIFO stack.
    items: Mutex<Vec<(u64, Disposable)>>,
    next_id: AtomicU64,
    /// Keeps the parent's abort listener registered; dropped on dispose.
    registration: Mutex<Option<AbortRegistration>>,
}

impl ScopeInner {
    fn dispose(&self) {
        if self.disposed.swap(true, Ordering::AcqRel) {
            return;
        }
        // Abort our own signal first: tasks observing `scope.signal()` stop.
        self.controller.abort();
        // Unregister from the parent so we do not keep its listener list alive.
        self.registration.lock().unwrap().take();
        // Run disposables LIFO, outside any lock.
        let mut items = {
            let mut guard = self.items.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        while let Some((_, disposable)) = items.pop() {
            disposable();
        }
    }
}

/// A structured-concurrency scope. Cloneable; all clones share one scope.
#[derive(Clone)]
pub struct Scope {
    inner: Arc<ScopeInner>,
}

impl Scope {
    /// Create a scope linked to `parent`. Disposing the scope, or aborting
    /// `parent`, tears the scope down.
    pub fn new(parent: AbortSignal) -> Self {
        let controller = AbortController::new();
        let signal = controller.signal();
        let inner = Arc::new(ScopeInner {
            signal,
            controller,
            disposed: AtomicBool::new(false),
            items: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            registration: Mutex::new(None),
        });

        let weak: Weak<ScopeInner> = Arc::downgrade(&inner);
        let registration = parent.on_abort(move || {
            if let Some(inner) = weak.upgrade() {
                inner.dispose();
            }
        });
        *inner.registration.lock().unwrap() = Some(registration);

        Self { inner }
    }

    /// A scope with no external parent: it disposes only when told to.
    pub fn detached() -> Self {
        Self::new(AbortController::new().signal())
    }

    /// The scope's own signal. Aborts when the scope disposes.
    pub fn signal(&self) -> AbortSignal {
        self.inner.signal.clone()
    }

    /// Whether the scope has disposed.
    pub fn is_disposed(&self) -> bool {
        self.inner.disposed.load(Ordering::Acquire)
    }

    /// Register a disposable. If the scope has already disposed, `disposable`
    /// runs immediately (mirroring `on_abort` semantics) and the returned id is
    /// spent.
    pub fn track<F>(&self, disposable: F) -> DisposableId
    where
        F: FnOnce() + Send + 'static,
    {
        if self.inner.disposed.load(Ordering::Acquire) {
            disposable();
            return DisposableId(0);
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.inner.items.lock().unwrap();
        if self.inner.disposed.load(Ordering::Acquire) {
            drop(guard);
            disposable();
            return DisposableId(0);
        }
        guard.push((id, Box::new(disposable)));
        DisposableId(id)
    }

    /// Remove a tracked disposable without running it. Returns `None` if it was
    /// already gone (spent id, or the scope disposed).
    pub fn untrack(&self, id: DisposableId) -> Option<Disposable> {
        if id.0 == 0 {
            return None;
        }
        let mut guard = self.inner.items.lock().unwrap();
        let pos = guard.iter().position(|(item_id, _)| *item_id == id.0)?;
        Some(guard.remove(pos).1)
    }

    /// Create a child scope linked to this one, so disposing the parent
    /// cascades into the child.
    pub fn child(&self) -> Scope {
        Scope::new(self.inner.signal.clone())
    }

    /// End the scope: abort its signal and run every disposable, LIFO.
    /// Idempotent.
    pub fn dispose(&self) {
        self.inner.dispose();
    }

    /// Create a cancellable [`Task`] owned by this scope. Disposing the scope
    /// cancels the task.
    pub fn task(&self) -> Task {
        let controller = AbortController::new();
        let signal = controller.signal();
        let cancel = controller.clone();
        let id = self.track(move || cancel.abort_with("scope disposed"));
        Task {
            controller,
            signal,
            scope: Arc::downgrade(&self.inner),
            id,
        }
    }
}

impl std::fmt::Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scope")
            .field("disposed", &self.is_disposed())
            .finish()
    }
}

/// A cancellable unit of work that belongs to a [`Scope`].
///
/// The task itself does not run anything; it carries the [`AbortSignal`] that
/// the work races against (via [`cancellable`](crate::cancellable)) and
/// the bookkeeping that lets the scope cancel it. Dropping the task unregisters
/// it from the scope.
pub struct Task {
    controller: AbortController,
    signal: AbortSignal,
    scope: Weak<ScopeInner>,
    id: DisposableId,
}

impl Task {
    /// The signal to race work against. Aborts when the task is cancelled or
    /// the scope disposes.
    pub fn signal(&self) -> &AbortSignal {
        &self.signal
    }

    /// Cancel just this task.
    pub fn cancel(&self) {
        self.controller.abort_with("task cancelled");
    }

    /// Whether the task has been cancelled (directly or by scope disposal).
    pub fn is_cancelled(&self) -> bool {
        self.signal.is_aborted()
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        if let Some(inner) = self.scope.upgrade() {
            let mut guard = inner.items.lock().unwrap();
            if let Some(pos) = guard.iter().position(|(id, _)| *id == self.id.0) {
                let _ = guard.remove(pos);
            }
        }
    }
}

impl std::fmt::Debug for Task {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Task")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abort::AbortController;
    use crate::exec::{block_on, cancellable};
    use std::time::Duration;

    #[test]
    fn dispose_runs_disposables_lifo() {
        let scope = Scope::detached();
        let order = Arc::new(Mutex::new(Vec::new()));

        let o = Arc::clone(&order);
        scope.track(move || o.lock().unwrap().push(1));
        let o = Arc::clone(&order);
        scope.track(move || o.lock().unwrap().push(2));
        let o = Arc::clone(&order);
        scope.track(move || o.lock().unwrap().push(3));

        scope.dispose();
        assert_eq!(&*order.lock().unwrap(), &[3, 2, 1]);
        assert!(scope.is_disposed());

        // Idempotent: a second dispose runs nothing.
        scope.dispose();
        assert_eq!(order.lock().unwrap().len(), 3);
    }

    #[test]
    fn track_after_dispose_runs_immediately() {
        let scope = Scope::detached();
        scope.dispose();
        let ran = Arc::new(AtomicBool::new(false));
        let r = Arc::clone(&ran);
        let _ = scope.track(move || r.store(true, Ordering::SeqCst));
        assert!(ran.load(Ordering::SeqCst));
    }

    #[test]
    fn untrack_removes_without_running() {
        let scope = Scope::detached();
        let ran = Arc::new(AtomicBool::new(false));
        let r = Arc::clone(&ran);
        let id = scope.track(move || r.store(true, Ordering::SeqCst));
        assert!(scope.untrack(id).is_some());
        scope.dispose();
        assert!(!ran.load(Ordering::SeqCst));
    }

    #[test]
    fn parent_abort_cascades_into_child() {
        let controller = AbortController::new();
        let parent = Scope::new(controller.signal());
        let child = parent.child();
        let grandchild = child.child();

        assert!(!child.is_disposed());
        controller.abort();

        assert!(parent.is_disposed());
        assert!(child.is_disposed());
        assert!(grandchild.is_disposed());
    }

    #[test]
    fn aborting_a_scope_cancels_in_flight_tasks() {
        let controller = AbortController::new();
        let scope = Scope::new(controller.signal());
        let task = scope.task();

        // Simulate an in-flight task: it races its work against the task
        // signal. Abort the scope from another thread while it is pending.
        let c = controller.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            c.abort();
        });

        let outcome = block_on(cancellable(
            task.signal().clone(),
            std::future::pending::<u32>(),
        ));
        assert_eq!(outcome, None, "the in-flight task must be cancelled");
        assert!(scope.is_disposed());
        assert!(task.is_cancelled());
    }

    #[test]
    fn task_cancel_is_independent_of_scope() {
        let scope = Scope::detached();
        let task = scope.task();
        task.cancel();
        assert!(task.is_cancelled());
        assert!(!scope.is_disposed());
    }

    #[test]
    fn dropping_a_task_unregisters_it() {
        let scope = Scope::detached();
        {
            let _task = scope.task();
            // One disposable (the task's cancel hook) is registered.
            let count = scope.inner.items.lock().unwrap().len();
            assert_eq!(count, 1);
        }
        // Dropped task removed its hook.
        assert_eq!(scope.inner.items.lock().unwrap().len(), 0);
        scope.dispose();
    }
}
