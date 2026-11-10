//! Track N — the zero-copy message bus.
//!
//! One POSIX shared-memory segment holds every message in flight, so the bus
//! spans **processes**, not just runtimes. A publisher copies its bytes into a
//! free block **once**; every subscriber receives a [`Frame`] — an
//! `(offset, len)` pair — and JS builds a `Uint8Array` view over the same
//! mapping, so fan-out to N subscribers costs N frames, not N copies
//! (`contracts.md` §7).
//!
//! # Delivery model
//!
//! * A runtime [`join`]s once and subscribes by topic. Publishing to a topic
//!   reaches **every** subscriber, including the publisher's own runtime.
//! * Delivery is an inbox push, never a JS callback. The runtime's tick calls
//!   [`drain`] once, so the batch-per-drain rule (`contracts.md` §4) holds.
//! * A frame lives until its last holder releases it: the next [`drain`] of the
//!   same member, an explicit [`release`], or [`leave`].
//! * Payloads pick a size class (256 B … 1 MiB). A publisher never blocks: a
//!   full class or a full inbox drops, and [`stats`] counts it.
//!
//! # Limits
//!
//! A segment holds 64 members and 256 **live** topic names. A name holds its
//! slot while any member subscribes to it or a queued frame still names it; the
//! slot returns to the pool as soon as it is idle (checked when the table runs
//! out). A long-lived process may therefore cycle through any number of topic
//! names — only 256 *concurrently* live names are refused, and [`subscribe`]
//! then fails with "all 256 topic slots are in use".
//!
//! # Processes
//!
//! The segment is a POSIX shared-memory object named after the bus and the
//! effective UID; the first process creates it, later ones map it. The segment's
//! lock is process-shared **and robust**, so a process that dies mid-operation
//! does not wedge the bus — the next locker repairs the allocator from the
//! member rings. Members record their pid, and a dead pid is reaped on the next
//! join.
//!
//! This crate is a base layer: `std` + `libc`, no `v8`, no internal dependency.

mod alloc;
mod bus;
mod frame;
mod layout;
mod registry;
mod segment;

pub use self::bus::{
    alloc_owned, drain, has_arrivals, is_open, join, leave, open, publish, release, release_owned,
    segment, stats, subscribe, subscribed, unsubscribe,
};
pub use self::frame::Frame;
pub use self::layout::MAX_PAYLOAD;
pub use self::registry::MemberId;
pub use self::segment::{remove, Guard, Segment};

/// The default segment size, for diagnostics and tests.
pub fn segment_bytes() -> usize {
    layout::geometry().segment_len
}

/// Op namespace this crate owns (`contracts.md` §2).
pub const OP_PREFIX: &str = "op_bus_";

/// The `op_bus_*` op names this crate owns.
pub mod ops {
    /// Join (or create) the named bus and hand JS its arena.
    pub const OP_OPEN: &str = "op_bus_open";
    /// Join the bus as a member.
    pub const OP_JOIN: &str = "op_bus_join";
    /// Leave the bus, releasing everything this runtime still holds.
    pub const OP_LEAVE: &str = "op_bus_leave";
    /// Subscribe this runtime to a topic.
    pub const OP_SUBSCRIBE: &str = "op_bus_subscribe";
    /// Drop a topic subscription.
    pub const OP_UNSUBSCRIBE: &str = "op_bus_unsubscribe";
    /// Publish bytes on a topic; returns the inboxes reached.
    pub const OP_PUBLISH: &str = "op_bus_publish";
    /// Drain this runtime's arrivals as `[topic, offset, len]` triples.
    pub const OP_DRAIN: &str = "op_bus_drain";
    /// Release a drained frame before the next drain would.
    pub const OP_RELEASE: &str = "op_bus_release";
    /// `[published, dropped, freeBlocks]` for the whole segment.
    pub const OP_STATS: &str = "op_bus_stats";
}
