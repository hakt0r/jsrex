//! `procSignal(pid)` — process exit via `pidfd(2)`.

use std::collections::HashMap;
use std::io;
use std::os::unix::io::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use rt_ring::{Op, Reactor};
use rt_signals::CellId;

use crate::lock;

/// The state a `procSignal` cell holds. It starts [`Running`](ProcState::Running)
/// and moves to [`Exited`](ProcState::Exited) once, when the process exits.
///
/// The exit *status* is deliberately not captured: reaping it would consume the
/// child's status out from under the application. A caller that wants the status
/// can `waitpid(2)` the child itself; `procSignal` only answers "has it exited?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcState {
    /// The watched process is still alive.
    Running,
    /// The watched process has exited.
    Exited { pid: i32 },
}

/// Open a `pidfd` for `pid` (`pidfd_open(2)`, Linux 5.3+).
pub fn pidfd_open(pid: i32) -> io::Result<RawFd> {
    // SAFETY: a plain syscall; the pid is validated by the kernel.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::c_int, 0u32) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd as RawFd)
}

/// One watched process.
#[derive(Debug)]
pub struct ProcWatch {
    pid: i32,
    cell: CellId,
    exited: Arc<AtomicBool>,
    reported: bool,
}

impl ProcWatch {
    /// A watch for `pid` writing into `cell`; `exited` is set by the waiter.
    pub(crate) fn new(pid: i32, cell: CellId, exited: Arc<AtomicBool>) -> Self {
        Self {
            pid,
            cell,
            exited,
            reported: false,
        }
    }

    /// The watched pid.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// The cell this watch writes on exit.
    pub fn cell(&self) -> CellId {
        self.cell
    }

    /// Whether the waiter has observed the exit.
    pub fn has_exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    /// The exit state, returned exactly once per watch.
    pub(crate) fn take_exit(&mut self) -> Option<ProcState> {
        if self.reported || !self.has_exited() {
            return None;
        }
        self.reported = true;
        Some(ProcState::Exited { pid: self.pid })
    }
}

/// Shared `pidfd` waiter: **one** thread per runtime multiplexes every watched
/// `pidfd` with `epoll` and wakes the ring with an [`Op::Nop`] when a process
/// exits.
///
/// # Why a thread at all
///
/// A `pidfd` is poll-only: `read(2)` on it returns `EINVAL`, and the frozen
/// `op_ring_*` set (`contracts.md` §2) has no `POLL_ADD`. There is therefore no
/// way to park a `pidfd` directly on the ring. This thread is the bridge that
/// turns `pidfd` readiness into an ordinary ring completion, so the embedding
/// loop still sees process exits as wakeups from `rt-ring` and never needs a
/// second event source. One thread serves every watched process, so watching a
/// hundred processes costs one thread, not a hundred.
pub(crate) struct PidWaiter {
    epfd: RawFd,
    stop: RawFd,
    shutdown: Arc<AtomicBool>,
    map: Arc<Mutex<HashMap<RawFd, Arc<AtomicBool>>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PidWaiter {
    pub(crate) fn new(reactor: Arc<Reactor>) -> io::Result<Self> {
        // SAFETY: `epoll_create1`/`eventfd` allocate kernel objects; results are
        // checked and every fd is closed on the error paths.
        let epfd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if epfd < 0 {
            return Err(io::Error::last_os_error());
        }
        let stop = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if stop < 0 {
            let e = io::Error::last_os_error();
            unsafe { libc::close(epfd) };
            return Err(e);
        }
        if let Err(e) = register(epfd, stop) {
            unsafe {
                libc::close(stop);
                libc::close(epfd);
            }
            return Err(e);
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let map: Arc<Mutex<HashMap<RawFd, Arc<AtomicBool>>>> = Arc::new(Mutex::new(HashMap::new()));

        let thread = {
            let shutdown = Arc::clone(&shutdown);
            let map = Arc::clone(&map);
            std::thread::Builder::new()
                .name("rt-os-pidfd".to_string())
                .spawn(move || waiter_loop(epfd, stop, shutdown, map, reactor))
                .inspect_err(|_| {
                    // SAFETY: the waiter never started, so it owns nothing.
                    unsafe {
                        libc::close(stop);
                        libc::close(epfd);
                    }
                })?
        };

        Ok(Self {
            epfd,
            stop,
            shutdown,
            map,
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Start watching `pidfd`; `exited` is set (and the ring woken) when it
    /// becomes ready.
    pub(crate) fn watch(&self, pidfd: RawFd, exited: Arc<AtomicBool>) -> io::Result<()> {
        lock(&self.map).insert(pidfd, exited);
        if let Err(e) = register(self.epfd, pidfd) {
            lock(&self.map).remove(&pidfd);
            return Err(e);
        }
        Ok(())
    }
}

impl Drop for PidWaiter {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let one: u64 = 1;
        // SAFETY: wake the waiter; `stop` is a valid eventfd owned here.
        unsafe { libc::write(self.stop, &one as *const u64 as *const libc::c_void, 8) };
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
        // SAFETY: both fds are owned here and closed exactly once.
        unsafe {
            libc::close(self.stop);
            libc::close(self.epfd);
        }
    }
}

/// Register `fd` in `epfd` for readability.
fn register(epfd: RawFd, fd: RawFd) -> io::Result<()> {
    // SAFETY: `ev` is fully initialised; `epfd`/`fd` are valid.
    unsafe {
        let mut ev: libc::epoll_event = std::mem::zeroed();
        ev.events = libc::EPOLLIN as u32;
        ev.u64 = fd as u64;
        if libc::epoll_ctl(epfd, libc::EPOLL_CTL_ADD, fd, &mut ev) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The waiter loop: block in `epoll_wait`, and for each exited pidfd set its
/// flag, close the fd, and wake the reactor with a `Nop`.
fn waiter_loop(
    epfd: RawFd,
    stop: RawFd,
    shutdown: Arc<AtomicBool>,
    map: Arc<Mutex<HashMap<RawFd, Arc<AtomicBool>>>>,
    reactor: Arc<Reactor>,
) {
    let mut events: [libc::epoll_event; 64] = unsafe { std::mem::zeroed() };
    'outer: loop {
        // SAFETY: `events` is a valid array; a `-1` timeout blocks until ready.
        let n = unsafe { libc::epoll_wait(epfd, events.as_mut_ptr(), events.len() as i32, -1) };
        if n < 0 {
            if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            break;
        }
        for ev in events.iter().take(n as usize) {
            let fd = ev.u64 as RawFd;
            if fd == stop {
                let mut buf = [0u8; 8];
                // SAFETY: draining the eventfd we own.
                unsafe { libc::read(stop, buf.as_mut_ptr() as *mut libc::c_void, 8) };
                if shutdown.load(Ordering::Acquire) {
                    break 'outer;
                }
                continue;
            }

            let exited = lock(&map).remove(&fd);
            // SAFETY: `fd` is one we registered; DEL then close is correct.
            unsafe {
                libc::epoll_ctl(epfd, libc::EPOLL_CTL_DEL, fd, std::ptr::null_mut());
                libc::close(fd);
            }
            if let Some(flag) = exited {
                flag.store(true, Ordering::Release);
                // Wake the embedding loop: the Nop completion is the bridge
                // from `pidfd` readiness to `rt-ring`.
                let _ = reactor.submit(Op::Nop);
            }
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }
    }

    // Close anything still registered so no descriptor leaks on shutdown.
    let remaining: Vec<RawFd> = lock(&map).drain().map(|(fd, _)| fd).collect();
    for fd in remaining {
        // SAFETY: owned by us; closed exactly once.
        unsafe { libc::close(fd) };
    }
}
