//! Track F — the OS API.
//!
//! Owns the `op_os_*` JS ops: `timeSignal`, `procSignal` (pidfd), OS signals
//! (a process-wide `sigaction` handler feeding an `eventfd`), runtime metrics
//! and `which` (executable lookup on `PATH`). Kernel readiness goes through
//! [`rt_ring`]; nothing here wakes JS one event at a time — every change is
//! pushed as an `rt_signals` update and applied in a single batch per tick
//! (`contracts.md` §4).
//!
//! # Shape
//!
//! [`OsRuntime`] is the per-thread owner of every OS watcher. It borrows an
//! `Arc<Reactor>` from the embedding runtime, and on each loop tick its
//! [`tick`](OsRuntime::tick) reaps the ring's completions, turns them into
//! `Signals::set` calls, and polls its pure sources (timers and metrics):
//!
//! ```text
//!   reactor.wait().await ─▶ reactor.drain() ─▶ OsRuntime::tick(&mut signals)
//!                                                      │
//!                             Signals::set(...) × N  ──┘   (one drain ⇒ one batch)
//! ```
//!
//! [`OsRuntime`] also implements [`rt_signals::Source`], so an embedding loop
//! can hold it side by side with any other source.
//!
//! # How each watcher reaches the kernel
//!
//! * **`timeSignal`** is built on [`rt_signals::TimerSource`]. See [`time`] for
//!   why that composes better with the per-tick batch than a ring timeout.
//! * **`onSignal`** claims the signal process-wide with `sigaction`; the handler
//!   bumps an atomic and writes an `eventfd`, and the watch parks a single
//!   [`rt_ring::Op::Read`] on it. The completion *is* the wakeup.
//! * **`procSignal`** opens a `pidfd`. A `pidfd` is poll-only — `read(2)` on it
//!   is `EINVAL` — and the frozen `op_ring_*` set has no `POLL_ADD`. A small
//!   dedicated `epoll` waiter thread therefore turns `pidfd` readiness into an
//!   [`rt_ring::Op::Nop`] completion, so process exit still arrives as an
//!   ordinary ring wakeup. See [`proc`].
//! * **`metrics`** are ordinary cells fed from lock-free atomics plus the
//!   reactor's own in-flight count, so a dashboard is just another signal graph.
//!
//! # Kernel caveats
//!
//! * `pidfd_open(2)` needs Linux **5.3+**; `pidfd` in `epoll` is fine on the
//!   6.x baseline this workspace requires.
//! * `onSignal` does **not** rely on thread signal masks: the kernel may run
//!   the handler on any thread, and every delivery writes the same `eventfd`.
//!   That is what makes a process-directed signal (the VT handshake) reliable.
//! * `onSignal` changes the process signal disposition for the watched signal,
//!   so the embedded runtime owns that signal from then on.

pub mod metrics;
pub mod proc;
pub mod signal;
pub mod time;
pub mod which;

pub mod child;
pub mod dbus;
pub mod desktop;
pub mod output;
pub mod pipe;
#[cfg(feature = "plugin")]
pub mod plugin;
pub mod spawn;

mod os;

pub use child::{await_op, wait_for_exit, wait_status, Child, ExitStatus, SpawnSummary, Stash};
pub use metrics::{Metrics, MetricsCells, MetricsSource};
pub use os::OsRuntime;
pub use output::{run_to_completion, Output};
pub use pipe::{Stream, DEFAULT_BUF_SIZE};
pub use proc::{ProcState, ProcWatch};
pub use signal::SignalWatch;
pub use spawn::{spawn, SpawnSpec, Spawned, Stdio};
pub use time::TimeSignal;
pub use which::{which, which_in};

/// Send `signo` to `pid` (`kill(2)`).
pub fn kill_pid(pid: i32, signo: i32) -> std::io::Result<()> {
    // SAFETY: a plain `kill(2)` syscall.
    if unsafe { libc::kill(pid, signo) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// The current real user id.
pub fn uid() -> u32 {
    // SAFETY: `getuid()` cannot fail and touches no memory.
    unsafe { libc::getuid() }
}

/// The current real group id.
pub fn gid() -> u32 {
    // SAFETY: `getgid()` cannot fail and touches no memory.
    unsafe { libc::getgid() }
}

/// Frozen op names owned by this crate (see `contracts.md` §2).
pub mod ops {
    /// Create a periodic timer cell. Arg: `ms` (number). Returns a cell id.
    pub const OP_TIME_SIGNAL: &str = "op_os_time_signal";
    /// Watch a process by pid via `pidfd`. Arg: `pid` (number). Returns a cell id.
    pub const OP_PROC_SIGNAL: &str = "op_os_proc_signal";
    /// Watch an OS signal process-wide. Arg: `signo` (number). Returns a cell id.
    pub const OP_ON_SIGNAL: &str = "op_os_on_signal";
    /// Allocate the runtime metrics cells. Returns a record of cell ids.
    pub const OP_METRICS: &str = "op_os_metrics";
    /// Drop a watcher by cell id (scope disposal).
    pub const OP_UNWATCH: &str = "op_os_unwatch";
    /// Resolve an executable name on `PATH`. Arg: `name`. Returns its path or null.
    pub const OP_WHICH: &str = "op_os_which";
    /// The absolute path of the running runtime binary.
    pub const OP_EXE: &str = "op_os_exe";
    /// Send a signal to an arbitrary pid.
    pub const OP_KILL_PID: &str = "op_os_kill_pid";
    /// The current real user id.
    pub const OP_UID: &str = "op_os_uid";
    /// The current real group id.
    pub const OP_GID: &str = "op_os_gid";

    /// Spawn a child process; returns a handle and its piped streams.
    pub const OP_SPAWN: &str = "op_os_spawn";
    /// Read the next chunk from a child's stdout/stderr (zero-copy `BufRef`).
    pub const OP_READ: &str = "op_os_read";
    /// Write bytes to a child's stdin (backpressured).
    pub const OP_WRITE: &str = "op_os_write";
    /// Close a child's stdin.
    pub const OP_CLOSE_STDIN: &str = "op_os_close_stdin";
    /// Send a signal to a child.
    pub const OP_KILL: &str = "op_os_kill";
    /// Await a child's exit and return its status.
    pub const OP_WAIT: &str = "op_os_wait";
    /// Run a command to completion; return code + captured stdout/stderr.
    pub const OP_OUTPUT: &str = "op_os_output";
    /// Run a command to completion; return only its status.
    pub const OP_STATUS: &str = "op_os_status";

    /// Read the clipboard's text (`rt:desktop`).
    pub const OP_CLIPBOARD_READ: &str = "op_os_clipboard_read";
    /// Replace the clipboard's text (`rt:desktop`).
    pub const OP_CLIPBOARD_WRITE: &str = "op_os_clipboard_write";
    /// Open a URL or path via the XDG portal (`rt:desktop`).
    pub const OP_OPEN: &str = "op_os_open";
    /// Send a desktop notification (`rt:desktop`).
    pub const OP_NOTIFY: &str = "op_os_notify";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_TIME_SIGNAL,
        OP_PROC_SIGNAL,
        OP_ON_SIGNAL,
        OP_METRICS,
        OP_UNWATCH,
        OP_WHICH,
        OP_EXE,
        OP_KILL_PID,
        OP_UID,
        OP_GID,
        OP_SPAWN,
        OP_READ,
        OP_WRITE,
        OP_CLOSE_STDIN,
        OP_KILL,
        OP_WAIT,
        OP_OUTPUT,
        OP_STATUS,
        OP_CLIPBOARD_READ,
        OP_CLIPBOARD_WRITE,
        OP_OPEN,
        OP_NOTIFY,
    ];
}

/// The op namespace this crate owns.
pub const OP_PREFIX: &str = "op_os_";

/// Package pin reported for `contracts.md` §5 (this crate adds one third-party
/// dependency beyond the workspace's frozen `libc`: the desktop surface's
/// `arboard`; its D-Bus client is in-house).
pub const LIBC_PIN: &str = "=0.2.191";

/// Clipboard crate pin (contracts.md §5).
pub const ARBOARD_PIN: &str = "=3.7.0";

/// Lock a mutex, recovering from poisoning: a panicked producer must not take
/// the whole runtime down with it (matching `rt-ring`'s policy).
pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_names_are_namespaced_and_unique() {
        for op in ops::ALL {
            assert!(op.starts_with("op_os_"), "bad prefix: {op}");
        }
        let mut seen = ops::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), ops::ALL.len(), "duplicate op name");

        assert_eq!(ops::OP_TIME_SIGNAL, "op_os_time_signal");
        assert_eq!(ops::OP_PROC_SIGNAL, "op_os_proc_signal");
        assert_eq!(ops::OP_ON_SIGNAL, "op_os_on_signal");
        assert_eq!(ops::OP_METRICS, "op_os_metrics");
        assert_eq!(ops::OP_WHICH, "op_os_which");
        assert_eq!(ops::OP_EXE, "op_os_exe");
        assert_eq!(ops::OP_CLIPBOARD_READ, "op_os_clipboard_read");
        assert_eq!(ops::OP_CLIPBOARD_WRITE, "op_os_clipboard_write");
        assert_eq!(ops::OP_OPEN, "op_os_open");
        assert_eq!(ops::OP_NOTIFY, "op_os_notify");

        // One flat namespace: never borrow another track's prefix.
        for op in ops::ALL {
            for other in [
                "op_ring_",
                "op_sig_",
                "op_core_",
                "op_net_",
                "op_io_",
                "op_async_",
            ] {
                assert!(!op.starts_with(other), "op {op} borrows {other}");
            }
        }
    }

    #[test]
    fn owns_a_namespaced_prefix() {
        assert_eq!(OP_PREFIX, "op_os_");
        assert!(OP_PREFIX.starts_with("op_"));
    }

    #[test]
    fn pin_is_exact() {
        assert!(LIBC_PIN.starts_with('='), "libc pin must be exact");
        assert!(ARBOARD_PIN.starts_with('='), "arboard pin must be exact");
    }

    #[test]
    fn runtime_and_sources_are_send() {
        // `rt_signals::Source: Send`, and an embedding loop may move the OS
        // layer onto its runtime thread, so every public piece must be `Send`.
        fn assert_send<T: Send>() {}
        assert_send::<OsRuntime>();
        assert_send::<TimeSignal>();
        assert_send::<MetricsSource>();
        assert_send::<Metrics>();
        assert_send::<ProcWatch>();
        assert_send::<SignalWatch>();
    }
}
