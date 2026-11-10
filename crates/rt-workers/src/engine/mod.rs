//! Engine-gated `deno_core` extension for `rt-workers` (compiled only with
//! `--features engine`).
//!
//! This module is the thin bridge between the engine and the crate's pure-Rust
//! worker API ([`crate::WorkerHost`], [`crate::Worker`], message channels). Every
//! `op_worker_*` handler is a small `#[op2]` wrapper that calls that API; no
//! worker logic lives here. The base crate stays engine-free and fully testable
//! with the feature off (`ENGINE-FREE by default`), and this module simply does
//! not exist then.
//!
//! # One extension, two sides
//!
//! A worker is another runtime on its own thread, so the same op namespace is
//! used from two sides: the **parent** side ([`ops`], driven by a [`WorkerHost`])
//! and the **worker** side ([`port`], backed by the `WorkerContext` channels the
//! parent handed the body). Both are served by one extension ([`jsrex_workers`]).
//!
//! # Layout
//!
//! * [`state`] — the construction config ([`WorkerInner`]) and op state;
//! * [`spawn`] — the parent-side spawn op;
//! * [`ops`] — the other parent-side ops;
//! * [`port`] — the worker-side `parentPort` ops;
//! * [`bridge`] — the JSON op↔message bridge and the op error helpers.

mod bridge;
mod broadcast;
mod ops;
mod port;
mod spawn;
mod state;

use std::sync::mpsc::Sender;

use deno_core::Extension;

use crate::body::WorkerStartupError;
use crate::Message;

use self::broadcast::*;
use self::ops::*;
use self::port::*;
use self::spawn::*;

pub use bridge::JsValue;
pub use state::WorkerInner;
use state::Workers;

deno_core::extension!(
    jsrex_workers,
    ops = [
        op_worker_spawn,
        op_worker_post,
        op_worker_drain,
        op_worker_terminate,
        op_worker_shutdown,
        op_worker_wait,
        op_worker_post_to_parent,
        op_worker_port_cell,
        op_worker_is_worker,
        op_worker_broadcast_join,
        op_worker_broadcast_leave,
        op_worker_broadcast_post,
        op_worker_broadcast_take,
    ],
    options = { inner: WorkerInner },
    state = |state, config| {
        state.put(Workers::new(config.inner));
    },
);

/// Build the `rt-workers` extension from its construction-time config.
///
/// The parent binary calls this with [`WorkerInner::parent`]; a worker runtime
/// (built in `body.rs`) calls it with [`WorkerInner::worker`].
pub fn extension(inner: WorkerInner) -> Extension {
    jsrex_workers::init(inner)
}

/// The extension's registered name (as seen by `deno_core`).
pub const EXTENSION_NAME: &str = "jsrex_workers";

/// Post a [`WorkerStartupError`] to the parent on a worker body's behalf.
///
/// Used by `body.rs` when the worker runtime cannot be built or the module
/// fails; kept here so the engine-gated path is all in one module.
pub fn report_startup_error(outbound: &Sender<Message>, message: String) {
    let _ = outbound.send(Box::new(WorkerStartupError { message }));
}
