//! Track H — workers: worker threads and message passing.
//!
//! Owns the `op_worker_*` JS ops. A [`Worker`] runs a [`WorkerBody`] on its own
//! OS thread; messages cross over channels. A [`WorkerHost`] reaps state and
//! message arrivals into the runtime's own signal cells, applied in **one batch
//! per tick** — native sources never wake JS one message at a time
//! (`contracts.md` §4).
//!
//! # Engine-free by default
//!
//! The base build has no `deno_core`: a worker is just a thread plus a
//! [`WorkerBody`] hook, which makes the whole layer testable on its own. The
//! default body, [`ModuleBody`], runs a jsrex module through `rt-core` and is a
//! no-op-with-an-error-message when the engine is off.
//!
//! # Shutdown is a cascade
//!
//! Each hosted worker owns an `rt-async` [`Scope`](rt_async::Scope). Disposing
//! the scope fires the worker's stop signal; the host then joins the thread, so
//! shutdown is clean and leak-free.

#![deny(unsafe_code)]

mod body;
pub mod bus;
mod host;
mod worker;

/// The `deno_core` extension that bridges the `op_worker_*` ops to this crate's
/// pure-Rust worker API. Compiled only with `--features engine`; the default
/// build never touches `deno_core`.
#[cfg(feature = "engine-core")]
pub mod engine;

use std::any::Any;

pub use body::{
    downcast_ref, ModuleBody, WorkerBody, WorkerContext, WorkerSpec, WorkerStartupError,
};
#[cfg(feature = "engine-core")]
pub use engine::{extension, WorkerInner};
pub use host::{WorkerHost, WorkerId, WorkerReport};
pub use worker::{Worker, WorkerState};

/// A message crossing the worker boundary: type-erased, `Send`, engine-free.
pub type Message = Box<dyn Any + Send>;

/// Op namespace this crate owns (see `contracts.md` §2).
pub const OP_PREFIX: &str = "op_worker_";

/// The `op_worker_*` op names this crate owns.
pub mod ops {
    /// Spawn a worker; returns `[id, stateCell, messagesCell]`.
    pub const OP_SPAWN: &str = "op_worker_spawn";
    /// Post a message to a worker.
    pub const OP_POST: &str = "op_worker_post";
    /// The once-per-tick reap of every worker into the runtime's cells.
    pub const OP_DRAIN: &str = "op_worker_drain";
    /// Ask a worker to stop without joining.
    pub const OP_TERMINATE: &str = "op_worker_terminate";
    /// Stop a worker and join its thread.
    pub const OP_SHUTDOWN: &str = "op_worker_shutdown";
    /// Await a worker's clean exit.
    pub const OP_WAIT: &str = "op_worker_wait";
    /// In-worker: send a message to the parent (`parentPort.postMessage`).
    pub const OP_POST_TO_PARENT: &str = "op_worker_post_to_parent";
    /// In-worker: the cell carrying `parentPort` arrivals.
    pub const OP_PORT_CELL: &str = "op_worker_port_cell";
    /// Whether this runtime is a worker (it has a `parentPort`).
    pub const OP_IS_WORKER: &str = "op_worker_is_worker";
    /// Join the process-wide named broadcast bus for this runtime.
    pub const OP_BROADCAST_JOIN: &str = "op_worker_broadcast_join";
    /// Leave the broadcast bus (the runtime's last channel closed).
    pub const OP_BROADCAST_LEAVE: &str = "op_worker_broadcast_leave";
    /// Publish a message on a named broadcast channel to every other runtime.
    pub const OP_BROADCAST_POST: &str = "op_worker_broadcast_post";
    /// Drain this runtime's pending broadcast arrivals.
    pub const OP_BROADCAST_TAKE: &str = "op_worker_broadcast_take";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_SPAWN,
        OP_POST,
        OP_DRAIN,
        OP_TERMINATE,
        OP_SHUTDOWN,
        OP_WAIT,
        OP_POST_TO_PARENT,
        OP_PORT_CELL,
        OP_IS_WORKER,
        OP_BROADCAST_JOIN,
        OP_BROADCAST_LEAVE,
        OP_BROADCAST_POST,
        OP_BROADCAST_TAKE,
    ];
}

/// A failure posting to a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostError {
    /// The worker was asked to stop or was shut down.
    Terminated,
    /// The worker's body returned and dropped its receiver.
    Disconnected,
}

impl std::fmt::Display for PostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PostError::Terminated => write!(f, "worker is terminated"),
            PostError::Disconnected => write!(f, "worker is disconnected"),
        }
    }
}

impl std::error::Error for PostError {}

/// A failure shutting a worker down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerError {
    /// The worker body panicked; the thread's panic was caught at the join.
    Panicked,
}

impl std::fmt::Display for WorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorkerError::Panicked => write!(f, "worker thread panicked"),
        }
    }
}

impl std::error::Error for WorkerError {}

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
        assert_eq!(ops::OP_DRAIN, "op_worker_drain");
    }
}
