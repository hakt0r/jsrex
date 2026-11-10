//! The process-wide entry points: join, publish, drain, release.
//!
//! A process has at most one bus, chosen by name on first [`open`]. The segment
//! is leaked for the lifetime of the process, so the `SharedArrayBuffer` V8
//! wraps around it never outlives its memory.

use std::io;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::alloc;
use crate::frame::Frame;
use crate::layout;
use crate::registry::{self, MemberId};
use crate::segment::Segment;

/// Join the named bus, creating it when this process is the first.
pub fn open(name: &str) -> io::Result<&'static Segment> {
    let mut slot = lock();
    if let Some(segment) = *slot {
        if segment.name() == name {
            return Ok(segment);
        }
        return Err(io::Error::other(
            "rt:bus: this process already joined a differently named bus",
        ));
    }
    let segment: &'static Segment = Box::leak(Box::new(Segment::open(name)?));
    *slot = Some(segment);
    Ok(segment)
}

pub fn segment() -> Option<&'static Segment> {
    *lock()
}

pub fn join() -> io::Result<MemberId> {
    let segment = require()?;
    let guard = segment.lock()?;
    if guard.repaired() {
        alloc::rebuild(segment);
    }
    registry::join(segment)
}

pub fn leave(id: MemberId) {
    let Some(segment) = segment() else {
        return;
    };
    if let Ok(guard) = segment.lock() {
        if guard.repaired() {
            alloc::rebuild(segment);
        }
        registry::leave(segment, id);
    }
}

/// Subscribe this member to `topic`, claiming a topic slot on first use.
///
/// A segment holds 256 live names; a slot frees when no member subscribes to it
/// and no queued frame names it, so only names in concurrent use can exhaust the
/// table.
pub fn subscribe(id: MemberId, topic: &str) -> io::Result<()> {
    with(segment(), |segment| registry::subscribe(segment, id, topic)).unwrap_or_else(no_bus)
}

/// Copy `bytes` into a free block and hand the caller the only reference.
///
/// This is the owned-frame half of the bus: no inbox delivery, no subscriber
/// counter. Keep the [`Frame`] and pass it back to [`release_owned`] when the
/// payload is superseded.
pub fn alloc_owned(bytes: &[u8]) -> io::Result<Frame> {
    if bytes.len() > layout::MAX_PAYLOAD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "rt:bus: payload exceeds the {}-byte frame",
                layout::MAX_PAYLOAD
            ),
        ));
    }
    let len = bytes.len() as u32;
    with(segment(), |segment| {
        alloc::alloc(segment, bytes)
            .map(|offset| Frame { offset, len })
            .ok_or_else(no_block)
    })
    .unwrap_or_else(no_bus)
}

/// Drop the caller's reference to a frame from [`alloc_owned`]. A stale or
/// repeated release is a no-op, exactly like [`release`].
pub fn release_owned(frame: Frame) {
    let _ = with(segment(), |segment| alloc::release(segment, frame.offset));
}

pub fn unsubscribe(id: MemberId, topic: &str) -> io::Result<()> {
    with(segment(), |segment| {
        registry::unsubscribe(segment, id, topic)
    })
    .unwrap_or_else(no_bus)
}

fn no_bus<T>() -> io::Result<T> {
    Err(io::Error::other(
        "rt:bus: no bus is open, or its lock is unrecoverable",
    ))
}

fn no_block() -> io::Error {
    io::Error::other("rt:bus: no free block for the payload's size class")
}

/// Publish `bytes` on `topic`; returns the number of inboxes reached.
pub fn publish(topic: &str, bytes: &[u8]) -> usize {
    with(segment(), |segment| {
        registry::publish(segment, topic, bytes)
    })
    .unwrap_or(0)
}

pub fn drain(id: MemberId) -> Vec<(String, Frame)> {
    with(segment(), |segment| registry::drain(segment, id)).unwrap_or_default()
}

pub fn release(id: MemberId, frame: Frame) -> bool {
    with(segment(), |segment| registry::release(segment, id, frame)).unwrap_or(false)
}

/// `(published, dropped, free blocks)` for the whole segment.
pub fn stats() -> Option<(u64, u64, usize)> {
    with(segment(), registry::stats)
}

/// Whether this member has an arrival waiting to be drained.
pub fn has_arrivals(id: MemberId) -> bool {
    with(segment(), |segment| registry::has_arrivals(segment, id)).unwrap_or(false)
}

/// Whether this member still subscribes to anything.
pub fn subscribed(id: MemberId) -> bool {
    with(segment(), |segment| registry::subscribed(segment, id)).unwrap_or(false)
}

/// Whether this process has joined a bus.
pub fn is_open() -> bool {
    segment().is_some()
}

fn with<T>(segment: Option<&'static Segment>, f: impl FnOnce(&Segment) -> T) -> Option<T> {
    let segment = segment?;
    let guard = segment.lock().ok()?;
    if guard.repaired() {
        alloc::rebuild(segment);
    }
    Some(f(segment))
}

fn require() -> io::Result<&'static Segment> {
    segment().ok_or_else(|| io::Error::other("rt:bus: no bus is open in this process"))
}

fn slots() -> &'static Mutex<Option<&'static Segment>> {
    static SLOT: OnceLock<Mutex<Option<&'static Segment>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn lock() -> MutexGuard<'static, Option<&'static Segment>> {
    slots().lock().unwrap_or_else(PoisonError::into_inner)
}
