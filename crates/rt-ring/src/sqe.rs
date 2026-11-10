use std::io;
use std::sync::Mutex;

use io_uring::{squeue, IoUring};

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Queue one SQE (no `io_uring_enter`). Submissions are **batched**: the reactor
/// flushes everything queued in a single `io_uring_enter` at the next drain or
/// wait, so a tick that submits N sends still costs one syscall, not N. If the
/// submission queue is full we flush first, so a push is never lost.
pub(crate) fn push(ring: &mut IoUring, entry: &squeue::Entry) -> io::Result<()> {
    if ring.submission().is_full() {
        ring.submit()?;
    }
    {
        let mut sq = ring.submission();
        // SAFETY: callers keep every buffer alive until completion.
        unsafe { sq.push(entry) }.map_err(|_| {
            io::Error::new(io::ErrorKind::WouldBlock, "io_uring submission queue full")
        })?;
        sq.sync();
    }
    Ok(())
}

/// Queue one SQE and flush it immediately (one `io_uring_enter`). Used for ops
/// whose start must not wait for the next tick (general `op_ring_*`, recv arms).
pub(crate) fn push_and_submit(ring: &mut IoUring, entry: &squeue::Entry) -> io::Result<()> {
    push(ring, entry)?;
    ring.submit()?;
    Ok(())
}

/// Flush every queued SQE with one `io_uring_enter` (a zero-count no-op when
/// nothing is queued).
pub(crate) fn submit_queued(ring: &mut IoUring) -> io::Result<()> {
    ring.submit()?;
    Ok(())
}

/// Build an fd-taking opcode builder for either a raw or a fixed fd.
macro_rules! fd_new {
    ($fd:expr, $ctor:path $(, $arg:expr)* $(,)?) => {
        match $fd {
            FdRef::Raw(fd) => $ctor(types::Fd(fd) $(, $arg)*),
            FdRef::Fixed(idx) => $ctor(types::Fixed(idx) $(, $arg)*),
        }
    };
}

pub(crate) use fd_new;
