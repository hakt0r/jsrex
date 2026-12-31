use std::collections::{HashMap, HashSet};
use std::io;
use std::os::unix::io::{AsRawFd, RawFd};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use io_uring::IoUring;
use tokio::sync::Notify;

use crate::eval::{reap, Slab};
use crate::inner::Inner;
use crate::parker::{drive, Handshake};
use crate::sqe::submit_queued;
use crate::{
    kernel_supported, Completion, OpId, MIN_KERNEL_MAJOR, STATX_ARENA_SLOTS, STATX_BUF_LEN,
};

mod accessors;
mod submit;
mod wait;

/// The per-thread io_uring reactor.
///
/// A dedicated driver thread blocks in `io_uring_enter(GETEVENTS)` on the ring's
/// own fd and wakes the async side through [`Notify`]; no descriptor is ever
/// registered with another poller. Awaiters stay cooperative: they await the
/// notification plus their own timer, never a blocking enter.
pub struct Reactor {
    pub(crate) inner: Mutex<Inner>,
    /// The ring's fd. Owned by `inner.ring`; the driver thread only reads it.
    ring_fd: RawFd,
    /// Ops some future or body stream is reading outside the per-tick routing
    /// A drain moves their completions to `Inner::retained` instead of
    /// handing them to a watcher table; the watcher takes them from there.
    /// Persists across multishot re-arms and repeated reads.
    interest: Mutex<HashSet<OpId>>,
    /// Number of watched ops, so a drain skips the lock when nothing is watched.
    interest_live: AtomicUsize,
    /// Signalled by the driver thread once the ring has a completion.
    ready: Arc<Notify>,
    /// Lets the driver re-arm only after the completion queue was drained.
    handshake: Arc<Handshake>,
    /// Set on drop so the driver exits after its next wakeup.
    driver_stop: Arc<AtomicBool>,
    driver: Option<std::thread::JoinHandle<()>>,
    /// Active `wait_watched` callers. The driver only parks the ring while this
    /// is non-zero; otherwise the loop thread parks it inline.
    watchers: Arc<AtomicUsize>,
    /// A wake whose `Nop` has been submitted but not yet observed. Coalesces a
    /// burst of wakes into one `Nop`; the driver clears it once it wakes.
    wake_pending: Arc<AtomicBool>,
    /// Total completions reaped since creation. A listener's multishot ops keep
    /// `slab.live` positive forever, so idleness is measured by this moving.
    completions: AtomicU64,
}

impl std::fmt::Debug for Reactor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reactor")
            .field("fd", &self.ring_fd)
            .finish_non_exhaustive()
    }
}

impl Reactor {
    /// Create a reactor with a ring of at least `entries` slots (rounded up to
    /// a power of two). Fails with a clear error on a kernel older than
    /// [`MIN_KERNEL_MAJOR`] or outside a Tokio runtime context.
    pub fn new(entries: u32) -> io::Result<Self> {
        Self::with_recv_source(entries, true)
    }

    /// Internal: `prefer_buf_ring = false` forces the classic `ProvideBuffers`
    /// recv fallback so it can be exercised in tests.
    pub(crate) fn with_recv_source(entries: u32, prefer_buf_ring: bool) -> io::Result<Self> {
        if let Some(major) = current_kernel_major() {
            if !kernel_supported(major) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!(
                        "jsrex rt-ring requires Linux {MIN_KERNEL_MAJOR}.x or newer \
                         (multishot accept/recv + provided buffer rings); found {major}.x"
                    ),
                ));
            }
        }

        let entries = entries.max(2).next_power_of_two();
        let ring = build_ring(entries)?;
        let ring_fd = ring.as_raw_fd();

        let mut inner = Inner {
            ring,
            slab: Slab::new(entries as usize),
            ready: Vec::new(),
            ready_fds: Vec::new(),
            ready_creds: Vec::new(),
            retained: Vec::new(),
            deferred: Vec::new(),
            arenas: Vec::new(),
            free_ids: Vec::new(),
            pending_drop: Vec::new(),
            pool: Vec::new(),
            pending_pool: Vec::new(),
            ext: HashMap::new(),
            next_ext: 0,
            statx_arena: 0,
            recv: None,
            udp_recv: None,
            fd_recv: None,
            prefer_buf_ring,
            cq_scratch: Vec::new(),
            sq_dirty: false,
            rearm_scratch: Vec::new(),
            udp_rearm_scratch: Vec::new(),
            fd_rearm_scratch: Vec::new(),
            reg_syscalls: 0,
        };
        // Internal arena for `Statx` results (id 0). User arenas follow.
        inner.statx_arena = inner.add_arena(STATX_BUF_LEN, STATX_ARENA_SLOTS)?;

        let ready = Arc::new(Notify::new());
        let handshake = Arc::new(Handshake::new());
        let driver_stop = Arc::new(AtomicBool::new(false));
        let wake_pending = Arc::new(AtomicBool::new(false));
        let watchers = Arc::new(AtomicUsize::new(0));
        let driver = {
            let ready = Arc::clone(&ready);
            let handshake = Arc::clone(&handshake);
            let stop = Arc::clone(&driver_stop);
            let waking = Arc::clone(&wake_pending);
            let watchers = Arc::clone(&watchers);
            std::thread::Builder::new()
                .name("jsrex-ring-driver".into())
                .spawn(move || drive(ring_fd, ready, handshake, stop, waking, watchers))?
        };

        Ok(Reactor {
            inner: Mutex::new(inner),
            ring_fd,
            interest: Mutex::new(HashSet::new()),
            interest_live: AtomicUsize::new(0),
            ready,
            handshake,
            driver_stop,
            driver: Some(driver),
            watchers,
            wake_pending,
            completions: AtomicU64::new(0),
        })
    }
}

impl Drop for Reactor {
    fn drop(&mut self) {
        self.driver_stop.store(true, Ordering::Release);
        // Wake both driver states: the handshake wait and the blocking enter.
        self.handshake.wake();
        self.poke();
        if let Some(driver) = self.driver.take() {
            let _ = driver.join();
        }
    }
}

/// `user_data` for the cross-thread wake `Nop`. It is not a slab id, so `reap`
/// drops the completion instead of routing it.
const WAKE_DATA: u64 = u64::MAX;

/// How many yields a waiter may spend letting a completion burst land. Only
/// yields while the ready queue is still growing.
const COALESCE_YIELDS: usize = 16;
/// Coalescing spins for the inline park path. Each check re-reads the completion
/// queue; the loop only spins while completions are still arriving.
const COALESCE_SPINS: usize = 64;
/// Upper bound on one watched wait. A waiter inside a JS tick re-checks the
/// queue at least this often, so correctness never depends on a notification
/// edge landing in exactly the right window.
const WAIT_SLICE: Duration = Duration::from_millis(2);

/// Longest single inline park on the loop thread (see [`Reactor::wait`]).
pub(crate) const PARK_SLICE: Duration = Duration::from_millis(1);
/// Flush queued SQEs only when there is something to submit or the completion
/// queue overflowed. `IORING_SQ_CQ_OVERFLOW` means buffered CQEs are waiting for
/// an enter to be flushed; enter even when the SQ looks empty.
fn submit_if_dirty(inner: &mut Inner) -> io::Result<()> {
    if !inner.sq_dirty && !inner.ring.submission().cq_overflow() {
        return Ok(());
    }
    let result = submit_queued(&mut inner.ring);
    if result.is_ok() {
        inner.sq_dirty = false;
    }
    result
}

/// Flush queued SQEs, reap one tick's completions, and run one reclamation
/// pass. Shared by [`Reactor::drain`] and [`Reactor::drain_fresh`].
fn reap_fresh(inner: &mut Inner, out: &mut Vec<Completion>) -> usize {
    let _ = submit_if_dirty(inner);
    let n = reap(inner, out);
    inner.reclaim();
    n
}

/// Build the ring, stepping down in size when the kernel cannot account for it.
/// `io_uring_setup` answers `ENOMEM` when the user's locked-memory budget is
/// exhausted (many reactors, or a low `RLIMIT_MEMLOCK`); a smaller ring costs
/// batching, not correctness, so degrade instead of refusing to start.
fn build_ring(entries: u32) -> io::Result<IoUring> {
    let mut size = entries;
    loop {
        // NO_SQARRAY needs 6.6; degrade by feature level on an older kernel.
        let built = IoUring::builder()
            .setup_no_sqarray()
            .build(size)
            .or_else(|_| IoUring::new(size));
        match built {
            Ok(ring) => return Ok(ring),
            Err(e) if size > MIN_RING_ENTRIES && e.raw_os_error() == Some(libc::ENOMEM) => {
                size = (size / 2).max(MIN_RING_ENTRIES);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Smallest ring worth degrading to.
const MIN_RING_ENTRIES: u32 = 64;

/// Best-effort read of the running kernel's major version.
fn current_kernel_major() -> Option<u32> {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").ok()?;
    release
        .trim()
        .split(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty())?
        .parse()
        .ok()
}
