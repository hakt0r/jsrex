//! Async file operations built on the `rt-ring` reactor, zero-copy.
//!
//! Reads land directly in a registered arena slot and are named by a
//! [`BufRef`]; writes read straight from an arena [`BufRef`]. No payload bytes
//! are copied into user space on these paths.

use std::io;
use std::os::unix::io::RawFd;
use std::path::Path;
use std::time::Instant;

use rt_ring::{BufRef, Completion, FdRef, Op, OpId, Reactor};

use crate::arena::{ArenaLease, READ_SLOT};
use crate::{cstring, errno, DEADLINE};

/// Bound on how long a cancelled op may take to settle. Cancellation is a
/// kernel-side operation and completes without user-space progress.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);

/// Await the completion of `id` within the crate deadline.
///
/// Registers with the reactor like every other awaiter, so the loop's drain
/// hands the completion here instead of routing (and dropping) it. If no loop is
/// running, this future wakes on readiness and drains once itself.
pub(crate) async fn await_completion(reactor: &Reactor, id: OpId) -> io::Result<Completion> {
    let (completion, _refs) = await_completion_refs(reactor, id, Instant::now() + DEADLINE).await?;
    Ok(completion)
}

/// Await `id` and return its completion together with the payload refs it
/// delivered. The refs are taken **before** the watch is dropped: `unwatch_op`
/// releases any ref nobody took, so taking them afterwards would lose the
/// payload. A timeout cancels and reaps the op so its arena slot returns too.
pub(crate) async fn await_completion_refs(
    reactor: &Reactor,
    id: OpId,
    deadline: Instant,
) -> io::Result<(Completion, Vec<BufRef>)> {
    reactor.watch_op(id);
    let guard = WaitGuard { reactor, id };
    loop {
        if let Some(completion) = reactor.take_completion(id) {
            let refs = reactor.take_refs(id);
            return Ok((completion, refs));
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            drop(guard);
            cancel_and_reap(reactor, id).await;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("rt-io: op {id} did not complete in time"),
            ));
        };
        reactor.wait_watched(&[id], remaining).await?;
    }
}

/// Cancel `id` and wait for its terminal completion so its resources retire.
/// Every ref it delivered is released; the caller has abandoned them.
pub(crate) async fn cancel_and_reap(reactor: &Reactor, id: OpId) {
    reactor.unwatch_op(id);
    let cancel = reactor.submit(Op::Cancel { target: id }).ok();
    reactor.watch_op(id);
    if let Some(cancel) = cancel {
        reactor.watch_op(cancel);
    }
    let deadline = Instant::now() + SETTLE;
    loop {
        if reactor.take_completion(id).is_some() {
            break;
        }
        if let Some(cancel) = cancel {
            if let Some(completion) = reactor.take_completion(cancel) {
                if completion.result == -libc::ENOENT {
                    break;
                }
            }
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        if reactor.wait_watched(&[id], remaining).await.is_err() {
            break;
        }
    }
    for r in reactor.take_refs(id) {
        reactor.release(r);
    }
    reactor.unwatch_op(id);
    if let Some(cancel) = cancel {
        reactor.unwatch_op(cancel);
    }
}

struct WaitGuard<'a> {
    reactor: &'a Reactor,
    id: OpId,
}

impl Drop for WaitGuard<'_> {
    fn drop(&mut self) {
        self.reactor.unwatch_op(self.id);
    }
}

/// An open file descriptor. Closes the fd on drop.
#[derive(Debug)]
pub struct File {
    fd: RawFd,
}

impl File {
    /// Wrap an already-open fd. The `File` takes ownership and closes it.
    pub fn from_raw_fd(fd: RawFd) -> Self {
        File { fd }
    }

    /// The underlying raw fd. Do not close it while this `File` lives.
    pub fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

impl Drop for File {
    fn drop(&mut self) {
        // SAFETY: we own `fd` and never hand it out for closing.
        unsafe {
            libc::close(self.fd);
        }
    }
}

/// The bytes named by `r`, borrowed from `reactor`'s arena.
pub fn slice(reactor: &Reactor, r: BufRef) -> &[u8] {
    let arena = reactor.arena(r.arena);
    let start = r.offset as usize;
    &arena[start..start + r.len as usize]
}

/// Open `path` with `flags`/`mode` (raw `openat(2)` values).
pub async fn open(
    reactor: &Reactor,
    path: impl AsRef<Path>,
    flags: i32,
    mode: u32,
) -> io::Result<File> {
    let cpath = cstring(path.as_ref())?;
    let id = reactor.submit(Op::OpenAt {
        dirfd: libc::AT_FDCWD,
        path: cpath,
        flags,
        mode,
    })?;
    let c = await_completion(reactor, id).await?;
    if c.result < 0 {
        return Err(errno(c.result));
    }
    Ok(File::from_raw_fd(c.result))
}

/// Read a whole file, zero-copy, and return the bytes as a single [`BufRef`].
///
/// The caller owns the ref and **must** [`release`](Reactor::release) it when
/// done.
///
/// # Zero-copy at any size
///
/// A file that fits in one arena slot ([`READ_SLOT`], 1 MiB) is read into a
/// one-slot lease and returned whole — the fast path. A larger file is read into
/// a file-sized lease, so it is still returned as **one** `BufRef` and still
/// copied zero times. Leases are private to the read until the caller releases
/// the ref, so concurrent reads never alias; retired leases are pooled by
/// `rt-ring` and reused with no re-registration.
///
/// Files up to ~4 GiB are supported (the ring addresses buffers with a `u32`
/// length); larger files are rejected with [`io::ErrorKind::InvalidInput`].
pub async fn read_file(reactor: &Reactor, path: impl AsRef<Path>) -> io::Result<BufRef> {
    let path = path.as_ref();
    let f = open(reactor, path, libc::O_RDONLY | libc::O_CLOEXEC, 0).await?;
    let lease = ArenaLease::acquire(reactor, READ_SLOT)?;
    let id = reactor.submit_read_into(
        FdRef::raw(f.as_raw_fd()),
        lease.id(),
        0,
        READ_SLOT as u32,
        0,
    )?;
    let (c, mut refs) = await_completion_refs(reactor, id, Instant::now() + DEADLINE).await?;
    if c.result < 0 {
        return Err(errno(c.result));
    }
    let r = refs.pop().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "rt-io: read produced no buffer")
    })?;

    if (r.len as usize) < READ_SLOT {
        // The read hit EOF before filling the slot: the whole file fit.
        return Ok(r);
    }

    // The slot filled, so the file is at least READ_SLOT bytes. Find its true
    // size, then decide: exactly one slot (done) or larger (own lease).
    let size = {
        let sref = crate::stat::stat(reactor, path).await?;
        let size = crate::stat::Stat::from_bytes(slice(reactor, sref))?.size;
        reactor.release(sref);
        size
    };
    if size <= READ_SLOT as u64 {
        return Ok(r);
    }
    reactor.release(r);
    if size > u32::MAX as u64 - READ_SLOT as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt-io: file is {size} bytes; reads above ~4 GiB are unsupported"),
        ));
    }

    // Read the whole file into its own file-sized lease: one slot, one BufRef,
    // still zero-copy, and never shared with a concurrent large read.
    let lease = ArenaLease::acquire(reactor, size as usize)?;
    let read_len = lease.slot().min(u32::MAX as usize) as u32;
    let id = reactor.submit_read_into(FdRef::raw(f.as_raw_fd()), lease.id(), 0, read_len, 0)?;
    let (c, mut refs) = await_completion_refs(reactor, id, Instant::now() + DEADLINE).await?;
    if c.result < 0 {
        return Err(errno(c.result));
    }
    refs.pop()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "rt-io: read produced no buffer"))
}

/// Read a whole file of any size into a `Vec`.
///
/// This is the fallback for files larger than [`READ_SLOT`]. The kernel writes
/// into the arena zero-copy; the bytes are then copied out into `Vec` because a
/// `Vec` — unlike a `BufRef` — can span many slots. That copy is the only one on
/// this path.
pub async fn read_file_to_vec(reactor: &Reactor, path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let f = open(reactor, path, libc::O_RDONLY | libc::O_CLOEXEC, 0).await?;
    let lease = ArenaLease::acquire(reactor, READ_SLOT)?;
    let mut out = Vec::new();
    let mut offset: u64 = 0;
    loop {
        let id = reactor.submit_read_into(
            FdRef::raw(f.as_raw_fd()),
            lease.id(),
            0,
            READ_SLOT as u32,
            offset,
        )?;
        let (c, mut refs) = await_completion_refs(reactor, id, Instant::now() + DEADLINE).await?;
        if c.result < 0 {
            return Err(errno(c.result));
        }
        let n = c.result as usize;
        if let Some(r) = refs.pop() {
            out.extend_from_slice(slice(reactor, r));
            reactor.release(r);
        }
        offset += n as u64;
        if n < READ_SLOT {
            return Ok(out);
        }
    }
}

/// Write JS-origin bytes to `path`, creating or truncating it.
///
/// The bytes are first staged into a cached, file-sized arena (a copy — this is
/// JS-origin data, not a kernel→JS payload, so it is outside the zero-copy
/// invariant), then written from there by the kernel with no further copy. The
/// staging arena is cached and only grows, so repeated writes do not
/// re-register per call.
pub async fn write_file_bytes(
    reactor: &Reactor,
    path: impl AsRef<Path>,
    data: &[u8],
) -> io::Result<()> {
    let path = path.as_ref();
    if data.is_empty() {
        // Nothing to stage; just create/truncate.
        let _f = open(
            reactor,
            path,
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC,
            0o644,
        )
        .await?;
        return Ok(());
    }
    if data.len() > u32::MAX as usize - READ_SLOT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "rt-io: write of {} bytes; writes above ~4 GiB are unsupported",
                data.len()
            ),
        ));
    }
    let lease = ArenaLease::acquire(reactor, data.len())?;
    debug_assert!(lease.slot() >= data.len());
    {
        // SAFETY: the staging arena has a slot of at least `data.len()` bytes and
        // nothing is in flight against it (the lease is exclusive); `data` is a
        // valid slice of the same length.
        let base = reactor.arena_ptr(lease.id()) as *mut u8;
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), base, data.len());
        }
    }
    let buf = BufRef {
        arena: lease.id(),
        offset: 0,
        len: data.len() as u32,
    };
    write_file(reactor, path, buf).await
}

/// Write `buf` (an arena [`BufRef`]) to `path`, creating or truncating it.
///
/// The bytes are read from the arena by the kernel; nothing is copied. The
/// caller keeps ownership of `buf` and must still release it.
pub async fn write_file(reactor: &Reactor, path: impl AsRef<Path>, buf: BufRef) -> io::Result<()> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_CLOEXEC;
    let f = open(reactor, path, flags, 0o644).await?;

    let total = buf.len as usize;
    let mut written = 0usize;
    while written < total {
        let sub = BufRef {
            arena: buf.arena,
            offset: buf.offset + written as u32,
            len: buf.len - written as u32,
        };
        let id = reactor.submit(Op::Write {
            fd: FdRef::raw(f.as_raw_fd()),
            buf: sub,
            offset: written as u64,
        })?;
        let c = await_completion(reactor, id).await?;
        if c.result < 0 {
            return Err(errno(c.result));
        }
        if c.result == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "rt-io: write returned 0 before the buffer was drained",
            ));
        }
        written += c.result as usize;
    }
    Ok(())
}
