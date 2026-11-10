//! Execution helpers.
//!
//! `rt-async` is engine-free and executor-agnostic: its futures are meant to be
//! driven by whatever event loop owns the thread (on jsrex that is the embedded
//! runtime's loop). We do not ship a task scheduler. We do ship two small
//! things every consumer needs:
//!
//! * [`block_on`] — a minimal single-threaded executor. It exists so the
//!   primitives are testable on their own and usable in simple, blocking
//!   contexts (for example a worker's own thread). It has no timer and no I/O.
//! * [`race`] / [`cancellable`] — the combinator that makes a task abortable:
//!   whichever of the work and the abort signal settles first wins.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use crate::abort::AbortSignal;

/// Which side of a [`race`] settled first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Either<A, B> {
    /// The first future completed.
    Left(A),
    /// The second future completed.
    Right(B),
}

/// Run a future to completion on the current thread, parking between wakeups.
///
/// Single-threaded and timer-free: if the future never resolves, this parks the
/// thread forever. It is the minimal executor the primitives' tests use; on
/// jsrex the embedded runtime drives the same futures instead.
pub fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWaker(std::thread::Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = Box::pin(future);

    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            // A wake issued before we park is retained as a token, so this is
            // not a lost-wakeup window.
            Poll::Pending => std::thread::park(),
        }
    }
}

/// The future returned by [`race`]. Both inner futures are boxed so the
/// combinator itself is always `Unpin`.
pub struct Race<A: Future, B: Future> {
    a: Pin<Box<A>>,
    b: Pin<Box<B>>,
}

impl<A: Future, B: Future> Future for Race<A, B> {
    type Output = Either<A::Output, B::Output>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Poll::Ready(value) = this.a.as_mut().poll(cx) {
            return Poll::Ready(Either::Left(value));
        }
        if let Poll::Ready(value) = this.b.as_mut().poll(cx) {
            return Poll::Ready(Either::Right(value));
        }
        Poll::Pending
    }
}

/// Run two futures concurrently; complete with whichever finishes first.
///
/// The loser is dropped once one side settles, so a `race` used to bound a task
/// also cancels it.
pub fn race<A, B>(a: A, b: B) -> Race<A, B>
where
    A: Future,
    B: Future,
{
    Race {
        a: Box::pin(a),
        b: Box::pin(b),
    }
}

/// Run `future`, but give up (returning `None`) if `signal` fires first.
///
/// This is the primitive behind "a task lives in a scope": the scope's signal
/// is passed here, and disposing the scope aborts the task.
pub async fn cancellable<F: Future>(signal: AbortSignal, future: F) -> Option<F::Output> {
    match race(future, signal.aborted()).await {
        Either::Left(value) => Some(value),
        Either::Right(()) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abort::AbortController;
    use std::time::Duration;

    #[test]
    fn block_on_drives_a_future_to_completion() {
        let value = block_on(async {
            let a = async { 1u32 };
            let b = async { 2u32 };
            a.await + b.await
        });
        assert_eq!(value, 3);
    }

    #[test]
    fn race_picks_the_ready_side() {
        let out = block_on(race(async { 10u32 }, std::future::pending::<u32>()));
        assert_eq!(out, Either::Left(10));
    }

    #[test]
    fn cancellable_returns_none_when_aborted_mid_flight() {
        let controller = AbortController::new();
        let c = controller.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            c.abort();
        });
        let out = block_on(cancellable(
            controller.signal(),
            std::future::pending::<u32>(),
        ));
        assert_eq!(out, None);
    }
}
