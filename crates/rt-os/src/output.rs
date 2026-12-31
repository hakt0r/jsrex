//! One-shot `output()`/`status()`: run a child to completion, capturing its
//! piped stdout and stderr.
//!
//! Both pipes are drained concurrently in one reactor loop, so a child that
//! writes a lot to one stream can never block on the other's full pipe.

use std::io;
use std::os::unix::io::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{ArenaId, Completion, FdRef, OpId, Reactor};

use crate::child::{wait_status, Stash};
use crate::spawn::Spawned;

/// The collected output of a one-shot command.
#[derive(Debug)]
pub struct Output {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Read a spawned child's piped outputs to EOF and reap it.
pub async fn run_to_completion<F>(
    mut spawned: Spawned,
    exited: Arc<AtomicBool>,
    reactor: &Reactor,
    stash: &Stash,
    buf_size: usize,
    drain: F,
) -> io::Result<Output>
where
    F: FnMut(),
{
    let slot_size = buf_size.max(4096);
    let arena = reactor.register_plain_arena(slot_size, 2)?;
    let mut pipes = [
        Drain::new(spawned.take_stdout(), 0),
        Drain::new(spawned.take_stderr(), 1),
    ];
    if let Some(fd) = spawned.take_stdin() {
        // A one-shot command supplies no stdin; close it so the child sees EOF.
        // SAFETY: the parent's write end is owned here and closed once.
        unsafe { libc::close(fd) };
    }

    let result = drain_all(
        reactor,
        arena,
        slot_size as u32,
        &mut pipes,
        &exited,
        stash,
        spawned.pid,
        drain,
    )
    .await;
    reactor.drop_arena(arena);
    result?;

    let status = wait_status(spawned.pid)?;
    let [stdout_pipe, stderr_pipe] = pipes;
    Ok(Output {
        code: status.code,
        signal: status.signal,
        success: status.success(),
        stdout: stdout_pipe.buf,
        stderr: stderr_pipe.buf,
    })
}

/// One pipe being drained.
struct Drain {
    fd: Option<RawFd>,
    slot: u32,
    op: Option<OpId>,
    eof: bool,
    buf: Vec<u8>,
}

impl Drain {
    fn new(fd: Option<RawFd>, slot: u32) -> Self {
        Self {
            fd,
            slot,
            op: None,
            eof: fd.is_none(),
            buf: Vec::new(),
        }
    }

    fn done(&self) -> bool {
        self.eof
    }
}

async fn drain_all<F>(
    reactor: &Reactor,
    arena: ArenaId,
    slot_size: u32,
    pipes: &mut [Drain; 2],
    exited: &Arc<AtomicBool>,
    stash: &Stash,
    pid: i32,
    mut drain: F,
) -> io::Result<()>
where
    F: FnMut(),
{
    // Builds (`cargo` under `deploy engine`) legitimately run for many minutes;
    // the cap only exists so a reactor that never reports cannot hang a
    // command forever. On expiry the child is killed so it cannot outlive the
    // caller and keep writing into a directory the caller has cleaned up.
    let deadline = Instant::now() + Duration::from_secs(3600);
    loop {
        drain();
        for pipe in pipes.iter_mut() {
            if let Some(c) = pipe.op.and_then(|op| stash.take(op)) {
                pipe.op = None;
                route(reactor, pipe, c)?;
            }
        }
        for pipe in pipes.iter_mut() {
            submit(reactor, arena, slot_size, pipe, stash)?;
        }
        let drained = pipes.iter().all(Drain::done);
        if drained && exited.load(Ordering::Acquire) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            // SAFETY: `pid` is the child this call spawned.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "rt:process: command did not finish within 1h and was killed",
            ));
        }
        reactor.wait(Duration::from_millis(50)).await?;
    }
}

fn submit(
    reactor: &Reactor,
    arena: ArenaId,
    slot_size: u32,
    pipe: &mut Drain,
    stash: &Stash,
) -> io::Result<()> {
    if pipe.eof || pipe.op.is_some() {
        return Ok(());
    }
    let Some(fd) = pipe.fd else { return Ok(()) };
    let op = reactor.submit_read_into(FdRef::raw(fd), arena, pipe.slot, slot_size, 0)?;
    stash.expect(op);
    pipe.op = Some(op);
    Ok(())
}

fn route(reactor: &Reactor, pipe: &mut Drain, c: Completion) -> io::Result<()> {
    if c.result < 0 {
        return Err(io::Error::from_raw_os_error(-c.result));
    }
    if c.result == 0 {
        pipe.eof = true;
        if let Some(fd) = pipe.fd.take() {
            // SAFETY: owned here; closed once at EOF.
            unsafe { libc::close(fd) };
        }
        return Ok(());
    }
    for r in reactor.take_refs(c.op) {
        let a = reactor.arena(r.arena);
        pipe.buf
            .extend_from_slice(&a[r.offset as usize..(r.offset + r.len) as usize]);
        reactor.release(r);
    }
    Ok(())
}
