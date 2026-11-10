//! `statx(2)` support.
//!
//! The kernel writes `struct statx` straight into the ring's internal statx
//! arena; [`stat`] returns the [`BufRef`] naming it. Decode it with
//! [`Stat::from_bytes`]. The caller owns the ref and must release it.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use rt_ring::{BufRef, Op, Reactor};

use crate::file::await_completion_refs;
use crate::{cstring, errno, DEADLINE};

/// A timestamp from a `struct statx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    pub secs: i64,
    pub nanos: u32,
}

impl Timestamp {
    /// Seconds since the Unix epoch as a float.
    pub fn as_secs_f64(&self) -> f64 {
        self.secs as f64 + self.nanos as f64 / 1e9
    }
}

/// File metadata, decoded from `struct statx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub size: u64,
    pub blocks: u64,
    pub blksize: u32,
    pub mode: u16,
    pub nlink: u32,
    pub uid: u32,
    pub gid: u32,
    pub ino: u64,
    pub dev_major: u32,
    pub dev_minor: u32,
    pub rdev_major: u32,
    pub rdev_minor: u32,
    pub atime: Timestamp,
    pub mtime: Timestamp,
    pub ctime: Timestamp,
    pub btime: Timestamp,
}

impl Stat {
    /// Whether the entry is a regular file.
    pub fn is_file(&self) -> bool {
        (self.mode as u32 & libc::S_IFMT) == libc::S_IFREG
    }

    /// Whether the entry is a directory.
    pub fn is_dir(&self) -> bool {
        (self.mode as u32 & libc::S_IFMT) == libc::S_IFDIR
    }

    /// Whether the entry is a symbolic link.
    pub fn is_symlink(&self) -> bool {
        (self.mode as u32 & libc::S_IFMT) == libc::S_IFLNK
    }

    /// Decode the raw `struct statx` bytes (a `stat` ref's slice).
    pub fn from_bytes(data: &[u8]) -> io::Result<Stat> {
        if data.len() < std::mem::size_of::<libc::statx>() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "rt-io: statx payload shorter than struct statx",
            ));
        }
        // `data` is a byte slice (align 1); `read_unaligned` copies the struct
        // out without requiring the pointer to be aligned.
        let stx = unsafe { std::ptr::read_unaligned(data.as_ptr() as *const libc::statx) };
        Ok(Stat {
            size: stx.stx_size,
            blocks: stx.stx_blocks,
            blksize: stx.stx_blksize,
            mode: stx.stx_mode,
            nlink: stx.stx_nlink,
            uid: stx.stx_uid,
            gid: stx.stx_gid,
            ino: stx.stx_ino,
            dev_major: stx.stx_dev_major,
            dev_minor: stx.stx_dev_minor,
            rdev_major: stx.stx_rdev_major,
            rdev_minor: stx.stx_rdev_minor,
            atime: ts(stx.stx_atime),
            mtime: ts(stx.stx_mtime),
            ctime: ts(stx.stx_ctime),
            btime: ts(stx.stx_btime),
        })
    }

    /// Decode a `stat` ref directly from a reactor's arena.
    pub fn from_ref(reactor: &Reactor, r: BufRef) -> io::Result<Stat> {
        Stat::from_bytes(crate::file::slice(reactor, r))
    }
}

fn ts(t: libc::statx_timestamp) -> Timestamp {
    // On Linux, `struct statx_timestamp` is `{ __s64 tv_sec; __u32 tv_nsec; }`.
    Timestamp {
        secs: t.tv_sec,
        nanos: t.tv_nsec,
    }
}

/// `statx(2)` a path (following symlinks).
///
/// Returns a [`BufRef`] into the ring's internal statx arena; the caller owns
/// it and must [`release`](Reactor::release) it. The arena has a bounded number
/// of slots: when concurrent stats exhaust it, wait for one to free instead of
/// failing the request.
pub async fn stat(reactor: &Reactor, path: impl AsRef<Path>) -> io::Result<BufRef> {
    stat_within(reactor, path, Instant::now() + DEADLINE).await
}

/// `stat` with an explicit deadline. A timeout cancels and reaps the op, so the
/// statx arena slot is returned instead of leaking.
pub(crate) async fn stat_within(
    reactor: &Reactor,
    path: impl AsRef<Path>,
    deadline: Instant,
) -> io::Result<BufRef> {
    let cpath = cstring(path.as_ref())?;
    let id = loop {
        let op = Op::Statx {
            dirfd: libc::AT_FDCWD,
            path: cpath.clone(),
            flags: 0,
            mask: libc::STATX_BASIC_STATS | libc::STATX_BTIME,
        };
        match reactor.submit(op) {
            Ok(id) => break id,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err(e);
                };
                wait_for_slot(reactor, remaining).await?;
            }
            Err(e) => return Err(e),
        }
    };
    let (c, mut refs) = await_completion_refs(reactor, id, deadline).await?;
    if c.result < 0 {
        return Err(errno(c.result));
    }
    refs.pop().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "rt-io: statx produced no buffer",
        )
    })
}

/// Let other waiters drain and release their statx slots before retrying.
async fn wait_for_slot(reactor: &Reactor, remaining: Duration) -> io::Result<()> {
    reactor.wait(remaining).await?;
    let mut scratch = Vec::new();
    reactor.drain_fresh(&mut scratch);
    reactor.defer(scratch);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .expect("build tokio runtime")
    }

    #[test]
    fn statx_timeout_returns_its_slot() {
        runtime().block_on(async {
            let reactor = Reactor::new(64).expect("reactor");
            let path = std::env::temp_dir().join(format!("jsrex-stat-slot-{}", std::process::id()));
            std::fs::write(&path, b"x").expect("seed");
            let before = reactor.ready_refs();

            for _ in 0..300 {
                let timed_out = stat_within(&reactor, &path, Instant::now()).await;
                assert!(timed_out.is_err(), "an expired deadline must time out");
            }
            assert_eq!(
                reactor.ready_refs(),
                before,
                "timed-out statx refs are released"
            );

            let deadline = Instant::now() + Duration::from_millis(500);
            let r = stat_within(&reactor, &path, deadline)
                .await
                .expect("a statx slot must still be available");
            reactor.release(r);
            let _ = std::fs::remove_file(&path);
        });
    }
}
