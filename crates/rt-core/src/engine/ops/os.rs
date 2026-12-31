use rt_os::MetricsSource;
use rt_signals::TimerSource;
use std::ffi::CString;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deno_core::op2;
use deno_core::OpState;

use super::super::watchdog;
use super::super::RuntimeState;

/// `op_os_time_signal` — a cell that ticks every `ms`. Built on the pure
/// `rt_signals::TimerSource` (no reactor slot); polled once per tick.
#[op2(fast)]
pub(crate) fn op_os_time_signal(state: &mut OpState, ms: u32) -> u32 {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let cell = rt.signals.alloc(0u64);
    let interval = Duration::from_millis(u64::from(ms.max(1)));
    rt.timers
        .push(TimerSource::new(cell, interval, Instant::now()));
    cell
}

/// `op_os_proc_signal` — watch a process by pid (pidfd); returns its cell.
#[op2(fast)]
pub(crate) fn op_os_proc_signal(state: &mut OpState, pid: i32) -> Result<u32, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    rt.os.proc_signal(&mut rt.signals, pid)
}

/// `op_io_trace_enabled` — whether the trace signal enabled verbose tracing.
#[op2(fast)]
pub(crate) fn op_io_trace_enabled() -> bool {
    crate::trace::enabled()
}

/// `op_os_on_signal` — watch an OS signal process-wide; returns its cell.
#[op2(fast)]
pub(crate) fn op_os_on_signal(state: &mut OpState, signo: i32) -> Result<u32, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    rt.os.on_signal(&mut rt.signals, signo)
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct MetricsReply {
    connections: u32,
    in_flight_ops: u32,
    cells: u32,
    ticks: u32,
}

/// `op_os_metrics` — allocate the four metric cells and return their ids.
#[op2]
#[serde]
pub(crate) fn op_os_metrics(state: &mut OpState) -> MetricsReply {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let cells = rt.os.metrics(&mut rt.signals);
    if rt.metrics.is_none() {
        rt.metrics = Some(MetricsSource::new(
            cells,
            rt.os.metrics_handle(),
            Arc::clone(&rt.reactor),
        ));
    }
    MetricsReply {
        connections: cells.connections,
        in_flight_ops: cells.in_flight_ops,
        cells: cells.cells,
        ticks: cells.ticks,
    }
}

/// `op_os_args` — the script arguments the host set on this runtime.
#[op2]
#[serde]
pub(crate) fn op_os_args(state: &mut OpState) -> Vec<String> {
    state.borrow::<RuntimeState>().argv.clone()
}

/// `op_os_expect_block` — declare an expected synchronous block of up to `ms`
/// milliseconds (for example an FFI `poll(2)` the loop is about to enter), so
/// the watchdog tolerates exactly that long and no longer.
#[op2(fast)]
pub(crate) fn op_os_expect_block(ms: u32) {
    watchdog::expect_block(u64::from(ms));
}

/// `op_os_which` — the path of executable `name` on `PATH`, or `null`.
#[op2]
#[string]
pub(crate) fn op_os_which(#[string] name: String) -> Option<String> {
    rt_os::which(&name).map(|path| path.to_string_lossy().into_owned())
}

/// `op_os_exe` — the absolute path of the running runtime binary.
#[op2]
#[string]
pub(crate) fn op_os_exe() -> Result<String, io::Error> {
    std::env::current_exe().map(|path| path.to_string_lossy().into_owned())
}

/// `op_os_kill_pid` — send `signo` to an arbitrary process.
#[op2(fast)]
pub(crate) fn op_os_kill_pid(pid: i32, signo: i32) -> Result<(), io::Error> {
    rt_os::kill_pid(pid, signo)
}

/// `op_os_uid` — the current real user id.
#[op2(fast)]
pub(crate) fn op_os_uid() -> u32 {
    rt_os::uid()
}

/// `op_os_gid` — the current real group id.
#[op2(fast)]
pub(crate) fn op_os_gid() -> u32 {
    rt_os::gid()
}

/// `op_os_exit` — terminate this process after the host has finished its own
/// cleanup. A resident client can end up parked behind a browser or UI thread
/// that outlives its main module; returning from `run` is not always enough.
#[op2(fast)]
pub(crate) fn op_os_exit(code: i32) {
    std::process::exit(code);
}

fn cstring(text: String) -> Result<CString, io::Error> {
    CString::new(text).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "exec argument contains an interior NUL byte",
        )
    })
}

/// `op_os_exec` — replace this process image with `program` while keeping every
/// open descriptor and the pid, so pipes attached to this process stay attached.
/// Returns only on failure; on success the new image starts in this same process.
#[op2]
pub(crate) fn op_os_exec(
    #[string] program: String,
    #[serde] args: Vec<String>,
) -> Result<(), io::Error> {
    let program = cstring(program)?;
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push(program.clone());
    for arg in args {
        argv.push(cstring(arg)?);
    }
    let mut pointers: Vec<*const libc::c_char> = argv.iter().map(|arg| arg.as_ptr()).collect();
    pointers.push(std::ptr::null());
    // SAFETY: `program` and every entry in `pointers` are NUL-terminated C
    // strings kept alive by `argv` for the duration of the call, and the array
    // is NULL-terminated after the final argument.
    unsafe {
        libc::execv(program.as_ptr(), pointers.as_ptr());
    }
    Err(io::Error::last_os_error())
}

/// `op_os_unwatch` — drop any watcher by its cell id (scope disposal).
#[op2(fast)]
pub(crate) fn op_os_unwatch(state: &mut OpState, cell: u32) -> bool {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let before = rt.timers.len();
    rt.timers.retain(|timer| timer.cell() != cell);
    let timer_removed = rt.timers.len() != before;
    let file_removed = rt.files.remove(&cell).is_some();
    let env_removed = rt.envs.remove(&cell).is_some();
    timer_removed || file_removed || env_removed || rt.os.unwatch(cell)
}
