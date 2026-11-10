//! OS signals via a process-wide `sigaction` handler and an `eventfd`.
//!
//! A `signalfd` only sees a signal the calling thread has blocked. The kernel
//! delivers a process-directed signal (`kill_pid(..., PIDTYPE_TGID)`, which is
//! how the VT layer sends its release/acquire handshake) to *any* thread that
//! does not block it, so one unblocked worker silently takes the signal away
//! from a single-threaded `signalfd`.
//!
//! The handler below owns the signal for the whole process instead: the kernel
//! runs it wherever it likes, it bumps an atomic count and writes one
//! `eventfd`, and the watch's parked ring read turns that write into an
//! ordinary completion. Counts cannot be lost — the atomic is bumped before
//! the write, and the published value is the absolute count.

use std::io;
use std::os::unix::io::RawFd;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};

use rt_ring::{ArenaId, FdRef, OpId, Reactor};
use rt_signals::{CellId, Signals};

/// Bytes one `eventfd` read yields; the read only exists to park on the ring.
pub const EVENTFD_LEN: usize = 8;

/// One slot per signal number (`SIGRTMAX` is 64) so the handler can index.
const SLOT_COUNT: usize = 65;
/// Concurrent watches one signal can wake; each watch owns one `eventfd`.
const MAX_WATCHERS: usize = 16;
/// Process-wide callbacks one signal can carry (the trace toggles use two).
const MAX_HOOKS: usize = 2;
const NO_FD: i32 = -1;
const NO_HOOK: usize = 0;

static SLOTS: [Slot; SLOT_COUNT] = [const { Slot::NEW }; SLOT_COUNT];

struct Slot {
    count: AtomicU64,
    fds: [AtomicI32; MAX_WATCHERS],
    hooks: [AtomicUsize; MAX_HOOKS],
}

impl Slot {
    const NEW: Self = Self {
        count: AtomicU64::new(0),
        fds: [const { AtomicI32::new(NO_FD) }; MAX_WATCHERS],
        hooks: [const { AtomicUsize::new(NO_HOOK) }; MAX_HOOKS],
    };
}

/// The process-wide handler: async-signal-safe only (atomics, `write(2)`).
extern "C" fn dispatch(signo: libc::c_int) {
    let index = signo as usize;
    if index >= SLOT_COUNT {
        return;
    }
    let slot = &SLOTS[index];
    slot.count.fetch_add(1, Ordering::Relaxed);
    for hook in &slot.hooks {
        let raw = hook.load(Ordering::Acquire);
        if raw == NO_HOOK {
            continue;
        }
        // SAFETY: the only values ever stored in `hooks` are the `usize` of an
        // `extern "C" fn(c_int)` handed to `install_hook`.
        let hook: extern "C" fn(libc::c_int) = unsafe { std::mem::transmute(raw) };
        hook(signo);
    }
    let one: u64 = 1;
    for fd in &slot.fds {
        let fd = fd.load(Ordering::Acquire);
        if fd >= 0 {
            // SAFETY: `fd` is a blocking `eventfd` this module opened, and it is
            // never closed; `write(2)` is async-signal-safe.
            unsafe { libc::write(fd, &one as *const u64 as *const libc::c_void, EVENTFD_LEN) };
        }
    }
}

/// Run `hook` from the process-wide handler for `signo`. Idempotent: a hook
/// already registered for the signal is left alone.
pub fn install_hook(signo: i32, hook: extern "C" fn(libc::c_int)) -> io::Result<()> {
    let slot = slot(signo)?;
    let raw = hook as usize;
    if slot.hooks.iter().any(|h| h.load(Ordering::Acquire) == raw) {
        return Ok(());
    }
    let entry = match claim_hook(&slot.hooks, raw) {
        Some(entry) => entry,
        None => return Err(full(signo, "hooks")),
    };
    if let Err(e) = set_action(signo) {
        entry.store(NO_HOOK, Ordering::Release);
        return Err(e);
    }
    Ok(())
}

/// Claim `signo` for the process and open the `eventfd` a watch parks on.
///
/// The signal is *not* blocked: the handler catches it on whichever thread the
/// kernel picks, which is the whole point.
pub fn open(signo: i32) -> io::Result<SignalFd> {
    let slot = slot(signo)?;
    // Re-asserting the disposition on every claim heals a watcher created after
    // some other initialisation replaced it (rt-core's `SIGPIPE` ignore does).
    set_action(signo)?;
    let fd = eventfd()?;
    let index = match claim_fd(&slot.fds, fd) {
        Some(index) => index,
        None => return Err(full(signo, "watchers")),
    };
    Ok(SignalFd {
        signo,
        fd,
        index,
        base: slot.count.load(Ordering::Acquire),
    })
}

/// Park an `eventfd` read of one `u64` directly into `arena` slot 0.
///
/// The read only exists so the kernel has something to complete: the counter's
/// value is irrelevant, the count travels through [`SignalFd::deliveries`].
pub fn arm(reactor: &Reactor, fd: RawFd, arena: ArenaId) -> io::Result<OpId> {
    reactor.submit_read_into(FdRef::raw(fd), arena, 0, EVENTFD_LEN as u32, 0)
}

/// One watched OS signal: a registered `eventfd` plus the count it reads.
#[derive(Debug)]
pub struct SignalWatch {
    cell: CellId,
    source: SignalFd,
    /// Arena each parked read lands in (its slot 0). Registered once per watch.
    arena: ArenaId,
    /// The parked read, or `None` while it needs (re)arming — e.g. after a
    /// delivery, or when a previous arm failed because the submission queue was
    /// full. `OsRuntime` re-arms every unarmed watch on the next tick.
    op: Option<OpId>,
    published: u64,
}

impl SignalWatch {
    /// Wrap an opened [`SignalFd`], the arena its reads land in, and its parked
    /// read.
    pub fn new(cell: CellId, source: SignalFd, arena: ArenaId, op: OpId) -> Self {
        Self {
            cell,
            source,
            arena,
            op: Some(op),
            published: 0,
        }
    }

    /// The signal number this watch owns.
    pub fn signo(&self) -> i32 {
        self.source.signo()
    }

    /// The cell this watch writes.
    pub fn cell(&self) -> CellId {
        self.cell
    }

    /// The currently parked ring read, if any.
    pub fn op(&self) -> Option<OpId> {
        self.op
    }

    /// Whether a read is currently parked for this watch.
    pub fn is_armed(&self) -> bool {
        self.op.is_some()
    }

    /// Mark the parked read as consumed; the next tick re-arms it.
    pub fn disarm(&mut self) {
        self.op = None;
    }

    /// How many deliveries this watch has published.
    pub fn deliveries(&self) -> u64 {
        self.published
    }

    /// Apply a completed read. The `eventfd` read always returns its eight
    /// bytes; any other result (`EINTR`, a canceled read, …) is ignored.
    /// Returns whether the cell was advanced.
    pub fn on_completion(&mut self, result: i32, signals: &mut Signals) -> bool {
        if result as usize != EVENTFD_LEN {
            return false;
        }
        let deliveries = self.source.deliveries();
        if deliveries == self.published {
            return false;
        }
        self.published = deliveries;
        signals.set(self.cell, deliveries);
        true
    }

    /// Park a fresh read on the ring so the next delivery wakes the loop.
    pub fn rearm(&mut self, reactor: &Reactor) -> io::Result<()> {
        self.op = Some(arm(reactor, self.source.fd(), self.arena)?);
        Ok(())
    }
}

/// A claimed signal: the count baseline plus the `eventfd` whose registration
/// ends when this value drops.
#[derive(Debug)]
pub struct SignalFd {
    signo: i32,
    fd: RawFd,
    index: usize,
    base: u64,
}

impl SignalFd {
    /// The signal number.
    pub fn signo(&self) -> i32 {
        self.signo
    }

    /// The `eventfd` writes wake.
    pub fn fd(&self) -> RawFd {
        self.fd
    }

    /// Deliveries the process has seen since this claim was created.
    pub fn deliveries(&self) -> u64 {
        let total = SLOTS[self.signo as usize].count.load(Ordering::Acquire);
        total.saturating_sub(self.base)
    }
}

impl Drop for SignalFd {
    fn drop(&mut self) {
        let slot = &SLOTS[self.signo as usize];
        // The descriptor itself is never closed: a handler invocation may hold
        // its number across this moment, and closing it would let an unrelated
        // `open(2)` take the number and receive the stray `write(2)`. The watch
        // arena is not reclaimed either, so the descriptor shares its lifetime.
        let _ = slot.fds[self.index].compare_exchange(
            self.fd,
            NO_FD,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

/// The slot for `signo`, or `EINVAL` for a number the kernel cannot name.
fn slot(signo: i32) -> io::Result<&'static Slot> {
    let index = signo as usize;
    if signo <= 0 || index >= SLOT_COUNT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt-os: invalid signal number {signo}"),
        ));
    }
    Ok(&SLOTS[index])
}

/// Replace the process disposition with the dispatcher, keeping interrupted
/// syscalls restartable.
fn set_action(signo: i32) -> io::Result<()> {
    // SAFETY: `action` is zeroed and then fully initialised before the call;
    // `sigemptyset`/`sigaction` are the C ABI and the return value is checked.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = dispatch as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(signo, &action, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Claim a free `eventfd` cell, returning its index.
fn claim_fd(cells: &[AtomicI32], fd: RawFd) -> Option<usize> {
    cells.iter().position(|cell| {
        cell.compare_exchange(NO_FD, fd, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    })
}

/// Claim a free hook cell, returning it so a failed install can roll back.
fn claim_hook(cells: &[AtomicUsize], raw: usize) -> Option<&AtomicUsize> {
    cells.iter().find(|cell| {
        cell.compare_exchange(NO_HOOK, raw, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    })
}

fn full(signo: i32, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::OutOfMemory,
        format!("rt-os: too many signal {what} for signal {signo}"),
    )
}

fn eventfd() -> io::Result<RawFd> {
    // Blocking, not `EFD_NONBLOCK`: the ring read must stay pending until the
    // handler writes, instead of completing with `EAGAIN` and spinning the loop.
    // SAFETY: `eventfd` allocates a kernel object; the result is checked.
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd)
}
