//! Process-wide trace switch.
//!
//! `SIGUSR1` enables verbose tracing and `SIGUSR2` disables it again. Both ride
//! `rt_os::signal`'s process-wide dispatcher instead of installing their own
//! `sigaction`: a signal the runtime also watches through `onSignal` runs both
//! handlers, so neither silently replaces the other. The handler only stores to
//! a static atomic, which is async-signal-safe; JS asks for the current value
//! with `op_io_trace_enabled` at each trace site.

use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[cfg(unix)]
extern "C" fn enable(_: libc::c_int) {
    ENABLED.store(true, Ordering::Relaxed);
}

#[cfg(unix)]
extern "C" fn disable(_: libc::c_int) {
    ENABLED.store(false, Ordering::Relaxed);
}

#[cfg(unix)]
pub fn install() {
    // Best effort: tracing being unavailable must never fail a runtime.
    let _ = rt_os::signal::install_hook(libc::SIGUSR1, enable);
    let _ = rt_os::signal::install_hook(libc::SIGUSR2, disable);
}

#[cfg(not(unix))]
pub fn install() {}
