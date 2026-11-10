//! `op_os_*` handlers for the child-process surface (`rt:process`).
//!
//! These are thin `#[op2]` wrappers over `rt-os`'s child engine. Reads and
//! writes go straight to the ring (a read lands in an arena slot as a `BufRef`,
//! zero-copy per CONTRACTS §7); exit is awaited through the `pidfd` flag so the
//! reactor thread never blocks in `waitpid`.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deno_core::{op2, JsBuffer, OpState};
use rt_ring::{BufRef, FdRef, Op};

use rt_os::spawn::{SpawnSpec, Stdio};
use rt_os::{await_op, run_to_completion, ExitStatus, Stash, Stream, DEFAULT_BUF_SIZE};

use super::super::wire::Bytes;
use super::super::{BufRefArg, RuntimeState};
use super::ring::drain_route;

/// Deadline for a single read/write op (a hung child is a bug, not slowness).
const OP_DEADLINE: Duration = Duration::from_secs(30);

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct SpawnArgs {
    prog: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    env: Vec<(String, String)>,
    #[serde(default, rename = "clearEnv")]
    clear_env: bool,
    #[serde(rename = "stdinMode")]
    stdin_mode: String,
    #[serde(rename = "stdoutMode")]
    stdout_mode: String,
    #[serde(rename = "stderrMode")]
    stderr_mode: String,
    #[serde(default, rename = "bufSize")]
    buf_size: Option<usize>,
    #[serde(default)]
    uid: Option<u32>,
    #[serde(default)]
    gid: Option<u32>,
}

impl SpawnArgs {
    fn spec(&self) -> io::Result<SpawnSpec> {
        Ok(SpawnSpec {
            program: self.prog.clone(),
            args: self.args.clone(),
            cwd: self.cwd.clone(),
            env: self.env.clone(),
            clear_env: self.clear_env,
            uid: self.uid,
            gid: self.gid,
            stdin: Stdio::parse(&self.stdin_mode)?,
            stdout: Stdio::parse(&self.stdout_mode)?,
            stderr: Stdio::parse(&self.stderr_mode)?,
        })
    }

    fn buf_size(&self) -> usize {
        self.buf_size.unwrap_or(DEFAULT_BUF_SIZE)
    }
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct SpawnReply {
    handle: u32,
    pid: i32,
    stdin: bool,
    stdout: bool,
    stderr: bool,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ExitReply {
    code: Option<i32>,
    signal: Option<i32>,
    success: bool,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ReadReply {
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    reference: Option<BufRefArg>,
    eof: bool,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct OutputReply {
    code: Option<i32>,
    signal: Option<i32>,
    success: bool,
    stdout: Bytes,
    stderr: Bytes,
}

/// `op_os_spawn` — launch a child; returns its handle and which streams the
/// parent holds (`true` = piped).
#[op2]
#[serde]
pub(crate) fn op_os_spawn(
    state: &mut OpState,
    #[serde] args: SpawnArgs,
) -> Result<SpawnReply, io::Error> {
    let spec = args.spec()?;
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let (handle, summary) = rt.os.spawn_child(&spec, args.buf_size())?;
    Ok(SpawnReply {
        handle,
        pid: summary.pid,
        stdin: summary.stdin,
        stdout: summary.stdout,
        stderr: summary.stderr,
    })
}

/// `op_os_read` — read the next chunk from a child stream. Yields a zero-copy
/// `BufRef` (JS owns it and releases it), or `{ eof: true }` at end of stream.
#[op2]
#[serde]
pub(crate) async fn op_os_read(
    state: Rc<RefCell<OpState>>,
    #[smi] handle: i32,
    #[smi] which: i32,
) -> Result<ReadReply, io::Error> {
    let stream = stream_of(which)?;
    let (reactor, stash, ticket) = {
        let mut op_state = state.borrow_mut();
        let rt = op_state.borrow_mut::<RuntimeState>();
        let reactor = Arc::clone(&rt.reactor);
        let stash = rt.os.stash();
        (reactor, stash, rt.os.child_read(handle as u32, stream)?)
    };
    let Some((fd, arena, slot, len)) = ticket else {
        return Ok(ReadReply {
            reference: None,
            eof: true,
        });
    };
    let op = reactor.submit_read_into(FdRef::raw(fd), arena, slot, len, 0)?;
    stash.expect(op);
    let c = await_op(&reactor, &stash, op, Instant::now() + OP_DEADLINE, || {
        route(&state)
    })
    .await;
    let c = match c {
        Ok(c) => c,
        Err(error) => {
            // A deadline is not end-of-stream: closing the read end here would
            // SIGPIPE a child that is merely idle. The pipe stays open and the
            // caller may re-read.
            abandon_read(&reactor, &stash, op, || route(&state)).await;
            return Err(error);
        }
    };
    if c.result < 0 {
        release_refs(&reactor, op);
        return Err(io::Error::from_raw_os_error(-c.result));
    }
    if c.result == 0 {
        release_refs(&reactor, op);
        finish_read(&state, handle as u32, stream);
        return Ok(ReadReply {
            reference: None,
            eof: true,
        });
    }
    let mut refs = reactor.take_refs(op);
    let r = refs.pop().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "rt:process: read produced no buffer",
        )
    })?;
    for extra in refs {
        reactor.release(extra);
    }
    Ok(ReadReply {
        reference: Some(BufRefArg::from(r)),
        eof: false,
    })
}

/// `op_os_write` — write `data` to a child's stdin, waiting for the kernel to
/// accept it (backpressure). Bytes are staged in an arena (a JS-origin copy;
/// not a kernel→JS payload, so outside CONTRACTS §7).
#[op2]
pub(crate) async fn op_os_write(
    state: Rc<RefCell<OpState>>,
    #[smi] handle: i32,
    #[buffer] data: JsBuffer,
) -> Result<u32, io::Error> {
    let bytes: &[u8] = &data;
    let (reactor, stash, fd, arena, slot_size) = {
        let mut op_state = state.borrow_mut();
        let rt = op_state.borrow_mut::<RuntimeState>();
        let reactor = Arc::clone(&rt.reactor);
        let stash = rt.os.stash();
        let (fd, arena, slot_size) = rt.os.child_write_target(handle as u32)?;
        (reactor, stash, fd, arena, slot_size)
    };
    if bytes.is_empty() {
        return Ok(0);
    }
    if bytes.len() > slot_size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "rt:process: write of {} bytes exceeds the {slot_size}-byte pipe buffer",
                bytes.len()
            ),
        ));
    }
    stage(&reactor, arena, bytes);
    write_all(&reactor, &stash, fd, arena, bytes.len(), || route(&state)).await
}

/// `op_os_close_stdin` — close a child's stdin so it reads EOF.
#[op2(fast)]
pub(crate) fn op_os_close_stdin(state: &mut OpState, #[smi] handle: i32) -> Result<(), io::Error> {
    state
        .borrow_mut::<RuntimeState>()
        .os
        .child_close_stdin(handle as u32)
}

/// `op_os_kill` — send `signo` to a child.
#[op2(fast)]
pub(crate) fn op_os_kill(
    state: &mut OpState,
    #[smi] handle: i32,
    #[smi] signo: i32,
) -> Result<(), io::Error> {
    state
        .borrow_mut::<RuntimeState>()
        .os
        .child_kill(handle as u32, signo)
}

/// `op_os_wait` — resolve once a child exits, then reap its status. The wait is
/// driven by the `pidfd` readiness flag (never a blocking `waitpid`).
#[op2]
#[serde]
pub(crate) async fn op_os_wait(
    state: Rc<RefCell<OpState>>,
    #[smi] handle: i32,
) -> Result<ExitReply, io::Error> {
    let (reactor, pid, exited, cached) = {
        let mut op_state = state.borrow_mut();
        let rt = op_state.borrow_mut::<RuntimeState>();
        let reactor = Arc::clone(&rt.reactor);
        let (pid, exited, cached) = rt.os.child_wait_target(handle as u32)?;
        (reactor, pid, exited, cached)
    };
    if let Some(status) = cached {
        return Ok(exit_reply(status));
    }
    rt_os::wait_for_exit(&reactor, &exited, || route(&state)).await?;
    let status = rt_os::wait_status(pid)?;
    state
        .borrow_mut()
        .borrow_mut::<RuntimeState>()
        .os
        .child_set_status(handle as u32, status);
    Ok(exit_reply(status))
}

/// `op_os_output` — run a command to completion; return code + captured streams.
#[op2]
#[serde]
pub(crate) async fn op_os_output(
    state: Rc<RefCell<OpState>>,
    #[serde] args: SpawnArgs,
) -> Result<OutputReply, io::Error> {
    let (reactor, stash, spawned, exited) = {
        let mut op_state = state.borrow_mut();
        let rt = op_state.borrow_mut::<RuntimeState>();
        let reactor = Arc::clone(&rt.reactor);
        let stash = rt.os.stash();
        let spawned = rt_os::spawn::spawn(&args.spec()?)?;
        let exited = rt.os.watch_exit(spawned.pid)?;
        (reactor, stash, spawned, exited)
    };
    let out = run_to_completion(spawned, exited, &reactor, &stash, args.buf_size(), || {
        route(&state)
    })
    .await?;
    Ok(OutputReply {
        code: out.code,
        signal: out.signal,
        success: out.success,
        stdout: Bytes(out.stdout),
        stderr: Bytes(out.stderr),
    })
}

/// `op_os_status` — run a command to completion; return only its status. The
/// piped outputs are still drained so the child never blocks on a full pipe.
#[op2]
#[serde]
pub(crate) async fn op_os_status(
    state: Rc<RefCell<OpState>>,
    #[serde] args: SpawnArgs,
) -> Result<ExitReply, io::Error> {
    let (reactor, stash, spawned, exited) = {
        let mut op_state = state.borrow_mut();
        let rt = op_state.borrow_mut::<RuntimeState>();
        let reactor = Arc::clone(&rt.reactor);
        let stash = rt.os.stash();
        let spawned = rt_os::spawn::spawn(&args.spec()?)?;
        let exited = rt.os.watch_exit(spawned.pid)?;
        (reactor, stash, spawned, exited)
    };
    let out = run_to_completion(spawned, exited, &reactor, &stash, args.buf_size(), || {
        route(&state)
    })
    .await?;
    Ok(ExitReply {
        code: out.code,
        signal: out.signal,
        success: out.success,
    })
}

fn stream_of(which: i32) -> io::Result<Stream> {
    u32::try_from(which)
        .ok()
        .and_then(Stream::parse)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt:process: bad stream {which}"),
            )
        })
}

/// One central reactor drain: routes every ready completion to its owner, so a
/// child op never strands a signal/net completion and the tick never steals a
/// pipe completion (CONTRACTS §4 — one drain, one effect flush).
fn route(state: &Rc<RefCell<OpState>>) {
    let mut op_state = state.borrow_mut();
    let rt = op_state.borrow_mut::<RuntimeState>();
    drain_route(rt);
}

fn finish_read(state: &Rc<RefCell<OpState>>, handle: u32, stream: Stream) {
    state
        .borrow_mut()
        .borrow_mut::<RuntimeState>()
        .os
        .child_finish_read(handle, stream);
}

/// Give back every ref a completion delivered (a failed or EOF read may still
/// have consumed a provided-buffer slot).
fn release_refs(reactor: &rt_ring::Reactor, op: rt_ring::OpId) {
    for r in reactor.take_refs(op) {
        reactor.release(r);
    }
}

/// Abandon a timed-out child read: cancel it, let the central drain park its
/// terminal completion, and release the buffer ref so the pipe slot is not
/// orphaned under the next read.
async fn abandon_read<F>(reactor: &rt_ring::Reactor, stash: &Stash, op: rt_ring::OpId, mut drain: F)
where
    F: FnMut(),
{
    let _ = reactor.submit(Op::Cancel { target: op });
    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        drain();
        if stash.take(op).is_some() {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        let _ = reactor.wait(Duration::from_millis(5)).await;
    }
    release_refs(reactor, op);
    // A completion can land after the settle loop; releasing by op returns any
    // ref it routed to the ready queue, which would otherwise pin its slot.
    reactor.unwatch_op(op);
}

fn exit_reply(status: ExitStatus) -> ExitReply {
    ExitReply {
        code: status.code,
        signal: status.signal,
        success: status.success(),
    }
}

/// Copy JS-origin bytes into the write staging arena (the one permitted copy on
/// the write path; see CONTRACTS §7).
fn stage(reactor: &rt_ring::Reactor, arena: u32, bytes: &[u8]) {
    let base = reactor.arena_ptr(arena) as *mut u8;
    // SAFETY: the arena's slot is at least `bytes.len()` (checked by the caller)
    // and no write is in flight for this child.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), base, bytes.len()) };
}

async fn write_all<F>(
    reactor: &rt_ring::Reactor,
    stash: &Stash,
    fd: i32,
    arena: u32,
    total: usize,
    mut drain: F,
) -> Result<u32, io::Error>
where
    F: FnMut(),
{
    let mut written = 0usize;
    while written < total {
        let buf = BufRef {
            arena,
            offset: written as u32,
            len: (total - written) as u32,
        };
        // Offset 0 = `write(2)` for a non-seekable fd (io_uring's rule).
        let op = reactor.submit(Op::Write {
            fd: FdRef::raw(fd),
            buf,
            offset: 0,
        })?;
        stash.expect(op);
        let c = await_op(reactor, stash, op, Instant::now() + OP_DEADLINE, &mut drain).await?;
        if c.result < 0 {
            return Err(io::Error::from_raw_os_error(-c.result));
        }
        if c.result == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "rt:process: write returned 0 before the buffer was drained",
            ));
        }
        written += c.result as usize;
    }
    Ok(written as u32)
}
