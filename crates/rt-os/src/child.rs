//! A live child process: its pipes, their ring arenas, and its exit.
//!
//! Reads and writes go straight to the `rt-ring` reactor — a pipe read lands in
//! a registered arena slot and comes back as a [`BufRef`] (zero-copy, CONTRACTS
//! §7); a write reads straight from a staging arena. Exit is observed through a
//! `pidfd` (see [`crate::proc`]); `waitpid(2)` is only ever called *after* the
//! `pidfd` reports the child ready, so it never blocks the runtime thread.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::unix::io::RawFd;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rt_ring::{ArenaId, Completion, OpId, Reactor};

use crate::pipe::{ReadPipe, Stream, WritePipe, SLOTS};
use crate::spawn::Spawned;

/// How long a reaped child may keep unread pipe arenas before they are
/// reclaimed anyway. A reader that still wants the bytes reaches EOF long
/// before this; the bound exists for abandoned readers.
const EXIT_LINGER: Duration = Duration::from_secs(60);

/// Child-I/O completions routed by the central drain, held until claimed.
///
/// Every `op_os_*` I/O op registers with [`expect`](Self::expect) as it submits;
/// the shared `drain_route` path parks its completion here instead of dropping
/// it, so a running tick loop never steals a read or a write. Parking only the
/// ops we expect keeps the map from growing without bound.
#[derive(Clone, Default)]
pub struct Stash {
    inner: Arc<Mutex<StashInner>>,
    /// Expected ops outstanding. Most runtimes never spawn a child, and every
    /// completion passes through `park`; zero here keeps that on a load instead
    /// of a mutex acquisition.
    active: Arc<AtomicUsize>,
}

#[derive(Default)]
struct StashInner {
    parked: HashMap<OpId, Completion>,
    expected: HashSet<OpId>,
}

impl Stash {
    /// An empty stash.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark `op` as child-I/O owned, so its completion is parked rather than
    /// dropped by the central drain.
    pub fn expect(&self, op: OpId) {
        self.active.fetch_add(1, Ordering::AcqRel);
        crate::lock(&self.inner).expected.insert(op);
    }

    /// Park `c` if it is an op we expect; ignore every other routed completion.
    pub fn park(&self, c: Completion) {
        if self.active.load(Ordering::Acquire) == 0 {
            return;
        }
        let mut inner = crate::lock(&self.inner);
        if inner.expected.remove(&c.op) {
            inner.parked.insert(c.op, c);
            self.active.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// Take the parked completion for `op`, if it has arrived.
    pub fn take(&self, op: OpId) -> Option<Completion> {
        crate::lock(&self.inner).parked.remove(&op)
    }
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitStatus {
    /// The exit code, when the process exited normally.
    pub code: Option<i32>,
    /// The terminating signal, when the process was killed by one.
    pub signal: Option<i32>,
}

impl ExitStatus {
    /// Decode a raw `waitpid(2)` status.
    pub fn from_raw(status: libc::c_int) -> Self {
        if libc::WIFEXITED(status) {
            ExitStatus {
                code: Some(libc::WEXITSTATUS(status)),
                signal: None,
            }
        } else if libc::WIFSIGNALED(status) {
            ExitStatus {
                code: None,
                signal: Some(libc::WTERMSIG(status)),
            }
        } else {
            ExitStatus {
                code: None,
                signal: None,
            }
        }
    }

    /// `true` only for a clean, zero exit.
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Reap `pid` — call only once a `pidfd` has reported it ready, so this never
/// blocks the reactor.
pub fn wait_status(pid: i32) -> io::Result<ExitStatus> {
    let mut status: libc::c_int = 0;
    // SAFETY: `status` is a valid out-parameter; the child is already a zombie.
    let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(ExitStatus::from_raw(status))
}

/// A running child with its pipes.
#[derive(Debug)]
pub struct Child {
    pid: i32,
    exited: Arc<AtomicBool>,
    reactor: Arc<Reactor>,
    stdin: Option<WritePipe>,
    stdout: Option<ReadPipe>,
    stderr: Option<ReadPipe>,
    status: Option<ExitStatus>,
    exited_at: Option<Instant>,
}

impl Child {
    /// Build a child from `spawned`, registering a read arena for each piped
    /// output and a staging arena for a piped stdin.
    pub fn new(
        spawned: &mut Spawned,
        exited: Arc<AtomicBool>,
        reactor: Arc<Reactor>,
        buf_size: usize,
    ) -> io::Result<Self> {
        let slot_size = buf_size.max(4096);
        let mut stdin = None;
        let mut stdout = None;
        let mut stderr = None;
        if let Some(fd) = spawned.take_stdin() {
            let arena = reactor.register_plain_arena(slot_size, 2)?;
            stdin = Some(WritePipe {
                fd,
                arena,
                slot_size,
            });
        }
        if let Some(fd) = spawned.take_stdout() {
            let arena = reactor.register_plain_arena(slot_size, SLOTS as usize)?;
            stdout = Some(ReadPipe::new(fd, arena, slot_size as u32));
        }
        if let Some(fd) = spawned.take_stderr() {
            let arena = reactor.register_plain_arena(slot_size, SLOTS as usize)?;
            stderr = Some(ReadPipe::new(fd, arena, slot_size as u32));
        }
        Ok(Self {
            pid: spawned.pid,
            exited,
            reactor,
            stdin,
            stdout,
            stderr,
            status: None,
            exited_at: None,
        })
    }

    /// The child's pid.
    pub fn pid(&self) -> i32 {
        self.pid
    }

    /// The exit flag the `pidfd` waiter sets.
    pub fn exited(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.exited)
    }

    /// A cached exit status, if the child has been reaped.
    pub fn status(&self) -> Option<ExitStatus> {
        self.status
    }

    /// Remember the reaped status.
    pub fn set_status(&mut self, status: ExitStatus) {
        self.status = Some(status);
        self.exited_at.get_or_insert_with(Instant::now);
    }

    /// The next read to submit for `which`, or `None` at EOF.
    pub fn read_ticket(&mut self, which: Stream) -> Option<(RawFd, ArenaId, u32, u32)> {
        self.read_pipe_mut(which).and_then(ReadPipe::ticket)
    }

    /// Close a pipe on EOF (a closed read end is dead; nothing more arrives).
    pub fn finish_read(&mut self, which: Stream) {
        if let Some(p) = self.read_pipe_mut(which) {
            p.eof = true;
            // SAFETY: the fd is owned by this pipe and closed once here.
            unsafe { libc::close(p.fd) };
        }
    }

    /// The stdin write target: `(fd, arena, slot_size)`.
    pub fn write_target(&mut self) -> Option<(RawFd, ArenaId, usize)> {
        self.stdin.as_ref().map(|w| (w.fd, w.arena, w.slot_size))
    }

    /// Close the child's stdin (it then reads EOF).
    pub fn close_stdin(&mut self) {
        if let Some(w) = self.stdin.take() {
            // SAFETY: the fd is owned by this pipe and closed once here.
            unsafe { libc::close(w.fd) };
            self.reactor.drop_arena(w.arena);
        }
    }

    /// Send `signo` to the child.
    pub fn kill(&self, signo: i32) -> io::Result<()> {
        // SAFETY: `kill` is always safe to call; the pid is the child's.
        if unsafe { libc::kill(self.pid, signo) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// The parent's pipe ends, as a JS-facing summary.
    pub fn summary(&self) -> SpawnSummary {
        SpawnSummary {
            pid: self.pid,
            stdin: self.stdin.is_some(),
            stdout: self.stdout.is_some(),
            stderr: self.stderr.is_some(),
        }
    }

    /// `true` once the child is reaped and every piped output has hit EOF, or
    /// once it has been reaped for longer than [`EXIT_LINGER`]. The time bound
    /// reclaims a child whose reader was abandoned before EOF, which would
    /// otherwise pin its pipe arenas; a pipe past that point has no reader left.
    pub fn retire_ready(&self, now: Instant) -> bool {
        if self.status.is_none() {
            return false;
        }
        if self.pipes_done() {
            return true;
        }
        self.exited_at
            .is_some_and(|at| now.saturating_duration_since(at) >= EXIT_LINGER)
    }

    fn pipes_done(&self) -> bool {
        self.stdout.as_ref().map_or(true, |p| p.eof) && self.stderr.as_ref().map_or(true, |p| p.eof)
    }

    fn read_pipe_mut(&mut self, which: Stream) -> Option<&mut ReadPipe> {
        match which {
            Stream::Stdout => self.stdout.as_mut(),
            Stream::Stderr => self.stderr.as_mut(),
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // Best-effort non-blocking reap: a child that already exited must not be
        // left a zombie if nobody awaited its `status`.
        let mut raw: libc::c_int = 0;
        // SAFETY: `WNOHANG` never blocks; `raw` is a valid out-parameter.
        unsafe { libc::waitpid(self.pid, &mut raw, libc::WNOHANG) };
        if let Some(w) = self.stdin.take() {
            // SAFETY: owned here, closed once.
            unsafe { libc::close(w.fd) };
            self.reactor.drop_arena(w.arena);
        }
        for pipe in [self.stdout.take(), self.stderr.take()]
            .into_iter()
            .flatten()
        {
            if !pipe.eof {
                // SAFETY: owned here and not already closed at EOF.
                unsafe { libc::close(pipe.fd) };
            }
            self.reactor.drop_arena(pipe.arena);
        }
    }
}

/// Which of a child's streams are piped to the parent.
#[derive(Debug, Clone, Copy)]
pub struct SpawnSummary {
    pub pid: i32,
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
}

/// Await the completion of `want`, timing out after `deadline`. Completions for
/// other ops are routed and parked by `drain`, never dropped.
pub async fn await_op<F>(
    reactor: &Reactor,
    stash: &Stash,
    want: OpId,
    deadline: Instant,
    mut drain: F,
) -> io::Result<Completion>
where
    F: FnMut(),
{
    loop {
        if let Some(c) = stash.take(want) {
            return Ok(c);
        }
        drain();
        if let Some(c) = stash.take(want) {
            return Ok(c);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "rt:process: operation timed out",
            ));
        }
        reactor.wait(Duration::from_millis(50)).await?;
    }
}

/// Await `exited` becoming true, draining the ring on every pass.
///
/// [`Reactor::wait`] returns immediately while any completion is queued, so a
/// waiter that never drains would spin on the CPU and starve every other op on
/// the runtime thread. `drain` routes through the central `drain_route`, so no
/// op is stranded and none is stolen.
pub async fn wait_for_exit<F>(
    reactor: &Reactor,
    exited: &AtomicBool,
    mut drain: F,
) -> io::Result<()>
where
    F: FnMut(),
{
    while !exited.load(Ordering::Acquire) {
        drain();
        if !exited.load(Ordering::Acquire) {
            reactor.wait(Duration::from_millis(50)).await?;
        }
    }
    Ok(())
}
