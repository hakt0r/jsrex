use std::io;
use std::os::unix::io::RawFd;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use io_uring::EnterFlags;
use tokio::sync::Notify;

/// How many completions one enter waits for.
const PARK_WANT: u32 = 1;

/// Backoff after an unexpected `io_uring_enter` error, so a broken ring cannot
/// spin the driver. Never reached in steady state.
const DRIVER_RECHECK: Duration = Duration::from_millis(16);

/// Handshake between the driver thread and the draining thread: the driver
/// blocks in `io_uring_enter` until a completion is queued, signals the
/// executor, then waits for a drain before re-arming. Without the second half a
/// completion nobody drained yet would make `enter` return immediately and spin.
pub(crate) struct Handshake {
    epoch: Mutex<u64>,
    cv: Condvar,
}

impl Handshake {
    pub(crate) fn new() -> Self {
        Self {
            epoch: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn current(&self) -> u64 {
        self.epoch.lock().map(|g| *g).unwrap_or(0)
    }

    /// Called by the reactor after a drain left the completion queue empty.
    pub(crate) fn advance(&self) {
        let Ok(mut epoch) = self.epoch.lock() else {
            return;
        };
        *epoch = epoch.wrapping_add(1);
        self.cv.notify_all();
    }

    /// Wake a waiter without advancing the epoch, for a condition the driver
    /// re-checks itself (`stop`, or the watcher count reaching zero). Taking the
    /// mutex before notifying closes the check-then-wait race: a waiter either
    /// observes the new condition before it sleeps or is woken after it does.
    pub(crate) fn wake(&self) {
        let Ok(_guard) = self.epoch.lock() else {
            return;
        };
        self.cv.notify_all();
    }

    /// Block until the epoch moves past `from` or `done()` becomes true. No
    /// timeout: the driver has no timer work of its own, so only a real event
    /// ([`advance`](Self::advance), [`wake`](Self::wake)) or an external stop can
    /// return it.
    pub(crate) fn wait_change(&self, from: u64, done: impl Fn() -> bool) {
        let Ok(mut epoch) = self.epoch.lock() else {
            return;
        };
        while *epoch == from && !done() {
            epoch = match self.cv.wait(epoch) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
    }
}

/// The reactor's parking thread: block in `io_uring_enter` until a completion is
/// queued, wake the executor, then wait for the drain before parking again.
///
/// It only parks while a watcher (`wait_watched`) is active. The main loop parks
/// the ring itself (see `Reactor::wait`), and two `enter` waiters on one ring let
/// the kernel wake just one of them, so the two roles never overlap.
///
/// Both waits are edge-triggered: with no watcher the thread blocks on the
/// handshake until one arms or the reactor stops, and with a watcher it blocks
/// in `enter` until a completion — or the `Nop` a cross-thread `wake()` submits
/// — arrives. Nothing polls on a timer, so an idle runtime costs no wakeups.
pub(crate) fn drive(
    fd: RawFd,
    ready: Arc<Notify>,
    handshake: Arc<Handshake>,
    stop: Arc<AtomicBool>,
    wake_pending: Arc<AtomicBool>,
    watchers: Arc<AtomicUsize>,
) {
    while !stop.load(Ordering::Acquire) {
        if watchers.load(Ordering::Acquire) == 0 {
            let armed = || stop.load(Ordering::Acquire) || watchers.load(Ordering::Acquire) > 0;
            handshake.wait_change(handshake.current(), armed);
            continue;
        }
        let before = handshake.current();
        match enter(fd) {
            Ok(()) => {
                // The wake that produced this completion (or the completion
                // itself) has been observed: let the next `wake()` submit a new
                // `Nop`, otherwise coalescing would swallow every later wake.
                wake_pending.store(false, Ordering::Release);
                ready.notify_waiters();
                let done = || stop.load(Ordering::Acquire) || watchers.load(Ordering::Acquire) == 0;
                handshake.wait_change(before, done);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => std::thread::sleep(DRIVER_RECHECK),
        }
    }
}

/// Block the calling thread in `io_uring_enter(GETEVENTS, min_complete = 1)` for
/// at most `timeout`, submitting `to_submit` queued entries first. Returns as
/// soon as a completion is available; `false` means the slice expired with
/// nothing queued.
pub(crate) fn park(fd: RawFd, to_submit: u32, timeout: Duration) -> io::Result<bool> {
    enter_with(fd, to_submit, timeout)
}

/// `io_uring_enter(GETEVENTS, min_complete = 1)` with **no** timeout. Only a
/// completion returns it: a real event, or the `Nop` that [`crate::Reactor`]
/// submits to wake a parked enter. The driver runs no timers, so this is the
/// edge trigger rather than a poll.
fn enter(fd: RawFd) -> io::Result<()> {
    let flags = EnterFlags::GETEVENTS;
    // SAFETY: `fd` is the reactor's ring fd and outlives the driver thread. No
    // `to_submit` entries are passed because the shared submission ring is
    // flushed by whoever queued them; `min_complete = 1` asks the kernel to block
    // until a CQE is available. Without `EXT_ARG` the kernel reads the classic
    // `sigset`/size pair, so pass a null mask and its size (as `submit_and_wait`
    // does); there is no timeout pointer, so the wait is unbounded.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_io_uring_enter,
            fd as libc::c_long,
            0 as libc::c_long,
            PARK_WANT as libc::c_long,
            flags.bits() as libc::c_long,
            std::ptr::null::<libc::c_void>(),
            std::mem::size_of::<libc::sigset_t>() as libc::c_long,
        )
    };
    if ret >= 0 {
        return Ok(());
    }
    Err(io::Error::last_os_error())
}

fn enter_with(fd: RawFd, to_submit: u32, timeout: Duration) -> io::Result<bool> {
    let ts = KernelTimespec::from_duration(timeout);
    let arg = GeteventsArg::timeout(&ts);
    let flags = EnterFlags::GETEVENTS | EnterFlags::EXT_ARG;
    // SAFETY: `fd` is the reactor's ring fd and outlives the driver thread; the
    // `to_submit` entries are already in the shared submission ring, so this
    // hands the kernel work it owns; `arg` and the `ts` it points at outlive the
    // syscall.
    let ret = unsafe {
        libc::syscall(
            libc::SYS_io_uring_enter,
            fd as libc::c_long,
            to_submit as libc::c_long,
            PARK_WANT as libc::c_long,
            flags.bits() as libc::c_long,
            &arg as *const GeteventsArg,
            std::mem::size_of::<GeteventsArg>() as libc::c_long,
        )
    };
    if ret >= 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ETIME) {
        return Ok(false);
    }
    Err(error)
}

/// `struct __kernel_timespec` for the EXT_ARG timeout.
#[repr(C)]
struct KernelTimespec {
    tv_sec: i64,
    tv_nsec: i64,
}

impl KernelTimespec {
    fn from_duration(duration: Duration) -> Self {
        Self {
            tv_sec: duration.as_secs().min(i64::MAX as u64) as i64,
            tv_nsec: i64::from(duration.subsec_nanos()),
        }
    }
}

/// `struct io_uring_getevents_arg` — the EXT_ARG payload; `ts` is a user pointer
/// to the [`KernelTimespec`] above.
#[repr(C)]
struct GeteventsArg {
    sigmask: u64,
    sigmask_sz: u32,
    min_wait_usec: u32,
    ts: u64,
}

impl GeteventsArg {
    fn timeout(ts: &KernelTimespec) -> Self {
        Self {
            sigmask: 0,
            sigmask_sz: 0,
            min_wait_usec: 0,
            ts: ts as *const KernelTimespec as u64,
        }
    }
}
