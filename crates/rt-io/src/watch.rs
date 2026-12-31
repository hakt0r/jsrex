//! `fileSignal`: watch a path with inotify and push its contents as a signal.
//!
//! # How it wakes
//!
//! The inotify fd is armed as a single ring read into a dedicated arena slot
//! (`submit_read_into`). The kernel parks that read and completes it when the fd
//! becomes readable, so the runtime's normal `wait` → `drain` → `poll` tick is
//! woken exactly when something changes — there is no busy timer. Each
//! successful read carries a batch of events; the source parses the whole batch
//! (plus a non-blocking sweep of anything queued behind it) and reloads the file
//! **once**, then calls [`Signals::set`] a single time. Many events ⇒ one update
//! ⇒ one effect flush.
//!
//! # What it watches
//!
//! Two watches are armed:
//!
//! * the file itself (`IN_MODIFY | IN_ATTRIB | IN_CLOSE_WRITE | IN_DELETE_SELF |
//!   IN_MOVE_SELF | IN_DELETE | IN_MOVED_FROM`) — catches in-place writes;
//! * the parent directory, filtered by basename (`IN_CREATE | IN_MOVED_TO |
//!   IN_MOVED_FROM | IN_DELETE | IN_MODIFY | IN_CLOSE_WRITE | IN_ATTRIB`) —
//!   catches a file created or atomically replaced (`rename(2)` over the path),
//!   which gives the file a new inode and would otherwise be missed.
//!
//! If the watched path does not exist yet, only the directory watch is armed
//! (inotify has no "wait for creation" watch on the path itself), and the file
//! watch is (re)armed as soon as a matching directory event arrives.
//!
//! # What the cell holds
//!
//! The cell holds `Option<BufRef>`: a [`BufRef`] naming the file's bytes in the
//! watch's own arena, or `None` when the file is missing. Nothing is copied —
//! the kernel reads the file straight into the arena. Two content slots are used
//! so the previous contents stay valid while a reload is in flight; a third slot
//! holds the inotify event buffer.

use std::ffi::{CString, OsString};
use std::io;
use std::os::unix::io::RawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rt_ring::{BufRef, Completion, Op, OpId, Reactor};
use rt_signals::{CellId, Signals, Source};

use crate::inotify;

mod events;
mod reload;
mod watches;

/// Bytes per slot of a watch's arena. The file contents are read into a slot, so
/// files larger than this are observed truncated to this many bytes.
pub const FILE_SLOT: usize = 1 << 18; // 256 KiB
/// Slots in a watch's arena: two content slots (double-buffered) + one event
/// slot. Rounded up to a power of two by the ring.
pub const FILE_COUNT: usize = 4;

/// Size of the buffer the inotify fd is read into (must fit in an arena slot).
const EVENT_BUF: usize = 64 * 1024;
/// Arena slot used for the inotify event buffer.
const EVENT_SLOT: u32 = 2;

/// Mask for the file watch.
const FILE_MASK: u32 = libc::IN_MODIFY
    | libc::IN_ATTRIB
    | libc::IN_CLOSE_WRITE
    | libc::IN_DELETE_SELF
    | libc::IN_MOVE_SELF;

/// Mask for the parent-directory watch.
const DIR_MASK: u32 = libc::IN_CREATE
    | libc::IN_MOVED_TO
    | libc::IN_MOVED_FROM
    | libc::IN_DELETE
    | libc::IN_MODIFY
    | libc::IN_CLOSE_WRITE
    | libc::IN_ATTRIB;

/// The state of the ring-driven reload.
#[derive(Debug)]
enum Reload {
    Idle,
    /// `openat(2)` in flight.
    Opening(OpId),
    /// `submit_read_into` in flight; the bytes land in `slot`.
    Reading {
        fd: RawFd,
        op: OpId,
        slot: u32,
    },
}

/// A reactive view of a file, backed by inotify + the ring.
///
/// The cell holds `Option<BufRef>`: a ref into this watch's arena naming the
/// file's contents, or `None` when the file is missing. It is populated by the
/// first [`Source::poll`] and replaced on every change.
pub struct FileSignal {
    reactor: Arc<Reactor>,
    cell: CellId,
    path: PathBuf,
    cpath: CString,
    dir_cpath: Option<CString>,
    name: Option<OsString>,
    /// The watch's own arena.
    arena: rt_ring::ArenaId,
    /// Content slot the next reload reads into (0 or 1); toggles each reload.
    content_slot: u32,
    /// inotify instance; `-1` once closed.
    fd: RawFd,
    file_wd: Option<i32>,
    dir_wd: Option<i32>,
    /// The in-flight ring read on the inotify fd.
    watch: Option<OpId>,
    reload: Reload,
    /// Count of event batches seen; compared against `reload_events` to decide
    /// whether another reload is needed when the current one finishes.
    events: u64,
    reload_events: u64,
    /// A reload is wanted (initial load, or events since the last reload).
    dirty: bool,
    closed: bool,
}

impl FileSignal {
    /// Create a watch for `path`, allocating a cell in `signals` for its
    /// contents and a private arena on `reactor`.
    ///
    /// The cell starts at `None`; the first [`Source::poll`] loads the contents
    /// (through the ring) and calls [`Signals::set`]. Construction does no
    /// blocking file I/O.
    pub fn new(
        reactor: Arc<Reactor>,
        signals: &mut Signals,
        path: impl Into<PathBuf>,
    ) -> io::Result<Self> {
        let path = path.into();
        let fd = inotify::init()?;
        let cpath = crate::cstring(&path)?;
        let (dir_cpath, name) = split_path(&path)?;
        let arena = reactor.register_plain_arena(FILE_SLOT, FILE_COUNT)?;
        let cell = signals.alloc(None::<BufRef>);

        let mut fs = FileSignal {
            reactor,
            cell,
            path,
            cpath,
            dir_cpath,
            name,
            arena,
            content_slot: 0,
            fd,
            file_wd: None,
            dir_wd: None,
            watch: None,
            reload: Reload::Idle,
            events: 0,
            reload_events: 0,
            dirty: true,
            closed: false,
        };
        watches::arm_watches(&mut fs);
        watches::arm_watch_read(&mut fs)?;
        Ok(fs)
    }

    /// The cell this watch writes into.
    pub fn cell(&self) -> CellId {
        self.cell
    }

    /// The watched path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The watch's arena (for slicing a contents [`BufRef`]).
    pub fn arena(&self) -> rt_ring::ArenaId {
        self.arena
    }

    /// Whether [`Self::close`] has run.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The current contents, as a [`BufRef`]. `None` means "missing or not
    /// loaded yet". The bytes are `&reactor.arena()`[`r.offset..r.offset+r.len`].
    pub fn contents(&self, signals: &Signals) -> Option<BufRef> {
        signals.get::<Option<BufRef>>(self.cell).copied().flatten()
    }

    /// Stop watching: remove watches, cancel the pending ring read, close the
    /// fd. Idempotent. Any contents [`BufRef`] still in the cell is left held;
    /// the arena goes away with the reactor.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.cancel_read();
        self.release_reload_fd();
        self.teardown_inotify();
    }

    fn cancel_read(&mut self) {
        if let Some(op) = self.watch.take() {
            self.reactor.unwatch_op(op);
            let _ = self.reactor.submit(Op::Cancel { target: op });
        }
    }

    fn release_reload_fd(&mut self) {
        match std::mem::replace(&mut self.reload, Reload::Idle) {
            Reload::Opening(op) => {
                self.reactor.unwatch_op(op);
                let _ = self.reactor.submit(Op::Cancel { target: op });
            }
            Reload::Reading { fd, op, .. } => {
                self.reactor.unwatch_op(op);
                let _ = self.reactor.submit(Op::Cancel { target: op });
                close_fd(fd);
            }
            Reload::Idle => {}
        }
    }

    fn teardown_inotify(&mut self) {
        self.remove_watches();
        if self.fd >= 0 {
            // SAFETY: `fd` is our inotify instance.
            unsafe {
                libc::close(self.fd);
            }
        }
        self.fd = -1;
    }

    fn remove_watches(&mut self) {
        if let Some(wd) = self.file_wd.take() {
            inotify::rm_watch(self.fd, wd);
        }
        if let Some(wd) = self.dir_wd.take() {
            inotify::rm_watch(self.fd, wd);
        }
    }

    /// Process one tick's completions and (re)arm watches. Call this once per
    /// tick with the batch from a single [`Reactor::drain`].
    ///
    /// This is the integration entry point: `rt-core` drains the reactor once,
    /// routes each completion to its owner, and calls this. Completions that
    /// are not this source's are ignored. [`Source::poll`] does the same thing
    /// for standalone use, draining the reactor itself.
    ///
    /// [`Reactor::drain`]: rt_ring::Reactor::drain
    pub fn on_completions(&mut self, completions: &[Completion], signals: &mut Signals) {
        if self.closed {
            return;
        }
        for c in completions {
            self.on_completion(c, signals);
        }
        reload::start_reload(self);
        let _ = watches::arm_watch_read(self);
    }

    fn on_completion(&mut self, c: &Completion, signals: &mut Signals) {
        if Some(c.op) == self.watch {
            events::on_watch_completion(self, c);
            return;
        }
        let state = std::mem::replace(&mut self.reload, Reload::Idle);
        match state {
            Reload::Opening(op) if op == c.op => reload::on_open_completion(self, c, signals),
            Reload::Reading { fd, op, slot } if op == c.op => {
                reload::on_read_completion(self, c, fd, slot, signals)
            }
            other => self.reload = other,
        }
    }

    fn drive(&mut self, signals: &mut Signals) {
        if self.closed {
            return;
        }
        let mut out = Vec::new();
        self.reactor.drain(&mut out);
        self.on_completions(&out, signals);
    }
}

impl Source for FileSignal {
    fn poll(&mut self, signals: &mut Signals) {
        self.drive(signals);
    }
}

impl Drop for FileSignal {
    fn drop(&mut self) {
        self.close();
    }
}

fn split_path(path: &Path) -> io::Result<(Option<CString>, Option<OsString>)> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf);
    let dir_cpath = match &dir {
        Some(d) => Some(crate::cstring(d)?),
        None => None,
    };
    Ok((dir_cpath, path.file_name().map(OsString::from)))
}

fn close_fd(fd: RawFd) {
    // SAFETY: the caller owns `fd` and will not use it again.
    unsafe {
        libc::close(fd);
    }
}
