//! Track G — structured concurrency (Go-style).
//!
//! Owns the `op_async_*` JS ops: `join`, `waitGroup`, `semaphore` and `scope`.
//! Every task lives in a [`Scope`] tied to an [`AbortSignal`], so a cancelled
//! scope tears its tasks down as a cascade of disposals with no leaks.
//!
//! # Engine-free by construction
//!
//! This crate depends on **no other crate** — not `rt-signals`, not
//! `rt-ring`, not `deno_core`. It is a plain-Rust library over `std`'s
//! `Future`/`Waker` machinery, so it is testable on its own and usable by any
//! executor. On jsrex, `rt-core` drives these futures from the embedded
//! runtime's event loop; the op name constants below are the JS seam it
//! registers.
//!
//! # The primitives
//!
//! | Rust | JS (`rt:async`) | Shape |
//! |---|---|---|
//! | [`Scope`] / [`Task`] | `scope(signal, fn)` | disposal cascade |
//! | [`join_all`] | `join(tasks)` | results + first error |
//! | [`WaitGroup`] | `waitGroup()` | Go `sync.WaitGroup` |
//! | [`Semaphore`] | `semaphore(n)` | weighted, FIFO, cancellable |
//!
//! Non-goals, matching the rest of jsrex: no task scheduler, no timers, no I/O.
//! Those belong to the loop that drives the futures.

#![deny(unsafe_code)]

mod abort;
mod exec;
mod join;
mod scope;
mod semaphore;
mod waitgroup;

pub use abort::{AbortController, AbortRegistration, AbortSignal, Aborted};
pub use exec::{block_on, cancellable, race, Either, Race};
pub use join::{join, join_all, JoinAll};
pub use scope::{Disposable, DisposableId, Scope, Task};
pub use semaphore::{Acquire, Permit, Semaphore};
pub use waitgroup::{Wait, WaitGroup, WaitGroupGuard};

/// Op namespace this crate owns (see `contracts.md` §2).
pub const OP_PREFIX: &str = "op_async_";

/// The `op_async_*` op names this crate owns.
///
/// `rt-core` registers these against the engine; keeping the strings here means
/// the JS surface and the Rust implementation cannot drift apart silently.
pub mod ops {
    /// Create a scope linked to an abort signal; returns a scope id.
    pub const OP_SCOPE_NEW: &str = "op_async_scope_new";
    /// End a scope: cascade disposal, run its registered disposables.
    pub const OP_SCOPE_DISPOSE: &str = "op_async_scope_dispose";
    /// Register a disposable inside a scope.
    pub const OP_SCOPE_TRACK: &str = "op_async_scope_track";
    /// Await a set of tasks; collect results and the first error.
    pub const OP_JOIN: &str = "op_async_join";
    /// Create a wait group.
    pub const OP_WAITGROUP_NEW: &str = "op_async_waitgroup_new";
    /// `WaitGroup::add`.
    pub const OP_WAITGROUP_ADD: &str = "op_async_waitgroup_add";
    /// `WaitGroup::done`.
    pub const OP_WAITGROUP_DONE: &str = "op_async_waitgroup_done";
    /// `WaitGroup::wait` — resolves when the counter reaches zero.
    pub const OP_WAITGROUP_WAIT: &str = "op_async_waitgroup_wait";
    /// Create a weighted semaphore.
    pub const OP_SEMAPHORE_NEW: &str = "op_async_semaphore_new";
    /// Acquire `n` permits (cancellable).
    pub const OP_SEMAPHORE_ACQUIRE: &str = "op_async_semaphore_acquire";
    /// Release `n` permits.
    pub const OP_SEMAPHORE_RELEASE: &str = "op_async_semaphore_release";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_SCOPE_NEW,
        OP_SCOPE_DISPOSE,
        OP_SCOPE_TRACK,
        OP_JOIN,
        OP_WAITGROUP_NEW,
        OP_WAITGROUP_ADD,
        OP_WAITGROUP_DONE,
        OP_WAITGROUP_WAIT,
        OP_SEMAPHORE_NEW,
        OP_SEMAPHORE_ACQUIRE,
        OP_SEMAPHORE_RELEASE,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_names_are_namespaced_and_unique() {
        assert!(OP_PREFIX.starts_with("op_"));
        for op in ops::ALL {
            assert!(op.starts_with(OP_PREFIX), "bad prefix: {op}");
        }
        let mut seen = ops::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");
    }
}
