//! Track C — the signals layer.
//!
//! Native cells are fixed slots holding a value and a monotonic version
//! counter. Sources (the ring reactor, timers, inotify, process state) push
//! [`Update`]s into an [`UpdateBuffer`]. Once per loop tick, JS drains that
//! buffer through `op_sig_drain` and applies it inside a single `batch()`.
//!
//! Invariant (see `contracts.md` §4): one CQ drain ⇒ one effect flush.

pub mod ops;
pub mod shared;

mod buffer;
mod cells;
mod source;
mod timer;

pub use buffer::{Update, UpdateBuffer};
pub use cells::{Cell, CellId, Signals};
pub use source::Source;
pub use timer::TimerSource;
