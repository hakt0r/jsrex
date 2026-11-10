use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use deno_core::op2;
use deno_core::v8;
use deno_core::OpState;

use super::super::watchdog;
use super::super::RuntimeState;

/// `op_core_print` — the sink behind `console.log`/`console.error`.
///
/// A reader that closed the pipe must not take the process down: `EPIPE` is
/// "stdout is gone" and the line is dropped. Every other write error stays an
/// error the caller can observe (a JS exception from `console.log`).
#[op2(fast)]
pub(crate) fn op_core_print(
    #[string] stream: String,
    #[string] message: String,
) -> Result<(), io::Error> {
    if stream == "stderr" {
        write_line(io::stderr().lock(), &message)
    } else {
        write_line(io::stdout().lock(), &message)
    }
}

fn write_line(mut sink: impl Write, message: &str) -> io::Result<()> {
    match writeln!(sink, "{message}") {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::write_line;
    use std::io::{self, Write};

    struct Failing(io::ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(self.0, "sink failed"))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_closed_pipe_is_not_an_error() {
        assert!(write_line(Failing(io::ErrorKind::BrokenPipe), "line").is_ok());
    }

    #[test]
    fn other_write_errors_are_reported() {
        let error = write_line(Failing(io::ErrorKind::PermissionDenied), "line")
            .expect_err("a real write error must stay observable");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }
}

/// `op_core_timer_sleep` — resolves after `ms` milliseconds, on the runtime's
/// Tokio timer (no thread per timer).
#[op2]
pub(crate) async fn op_core_timer_sleep(#[smi] ms: u32) {
    tokio::time::sleep(Duration::from_millis(u64::from(ms))).await;
}

/// `op_core_tasks` — resolve finished deferred module ops. The driving loop
/// calls this once per tick, before the effect flush, so a module that finishes
/// work on its own thread lands in the same batch as every other native update.
#[op2(nofast)]
pub(crate) fn op_core_tasks(scope: &mut v8::PinScope) {
    crate::engine::plugin::drain(scope);
}

/// `op_core_wait` — park until the reactor has work, then report whether
/// anything is left that the loop must pump.
///
/// The driving loop (`__jsrexRun`) awaits this, runs exactly one tick, and
/// awaits again. Ring readiness — not a JS timer — sets the cadence, so the
/// server is pumped as fast as the kernel delivers events instead of once per
/// timer tick. `ms` is only an idle fallback: when the ring is quiet we still
/// wake so timer-driven sources make progress.
///
/// The idle answer is folded into this call because the loop needs it every
/// iteration; a probe op of its own was pure overhead. The drain stays in the
/// tick (`op_ring_drain`), which a module may drive by hand.
///
/// No wakeup is lost: [`Reactor::wait`] checks the completion queue before it
/// sleeps, and a completion that lands after the tick's drain but before this
/// call is still seen. One wakeup still means one drain and one effect flush
/// (`contracts.md` §4).
#[op2]
pub(crate) async fn op_core_wait(
    state: Rc<RefCell<OpState>>,
    #[smi] ms: u32,
    #[smi] pinned: u32,
) -> Result<bool, io::Error> {
    let (reactor, bus) = {
        let state = state.borrow();
        let rt = state.borrow::<RuntimeState>();
        // With nothing pinned, an idle runtime has no reason to wait again.
        if pinned == 0 && rt.is_idle() && !crate::engine::plugin::has_pending() {
            return Ok(true);
        }
        let bus = rt
            .bus
            .or_else(crate::engine::plugin::bus_member)
            .filter(|id| rt_bus::subscribed(*id));
        (Arc::clone(&rt.reactor), bus)
    };
    watchdog::beat();
    wait_for(&reactor, bus, Duration::from_millis(u64::from(ms))).await?;
    let state = state.borrow();
    Ok(state.borrow::<RuntimeState>().is_idle() && !crate::engine::plugin::has_pending())
}

/// The slice a subscriber waits before re-checking the bus. The reactor already
/// parks in slices of the same size, so this adds no new cadence; it only lets a
/// bus arrival return to the tick between ring waits.
const BUS_SLICE: Duration = Duration::from_millis(1);

/// Wait for ring readiness, a bus arrival, or the deadline. Without a
/// subscription this is the reactor's own wait, unchanged.
async fn wait_for(
    reactor: &rt_ring::Reactor,
    bus: Option<rt_bus::MemberId>,
    timeout: Duration,
) -> io::Result<()> {
    let Some(id) = bus else {
        return reactor.wait(timeout).await;
    };
    let deadline = Instant::now() + timeout;
    loop {
        if rt_bus::has_arrivals(id) || reactor.is_ready() {
            return Ok(());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        reactor.wait(remaining.min(BUS_SLICE)).await?;
    }
}

/// `op_core_ring_stats` — this runtime's reactor counters, for diagnostics.
#[op2]
#[serde]
pub(crate) fn op_core_ring_stats(state: &mut OpState) -> RingStats {
    let rt = state.borrow::<RuntimeState>();
    let reactor = &rt.reactor;
    RingStats {
        inflight: reactor.in_flight() as u32,
        retained: reactor.retained_completions() as u32,
        watched: reactor.watched_ops() as u32,
        arenas: reactor.arena_count() as u32,
        ready_refs: reactor.ready_refs() as u32,
        connections: connection_count(&rt),
        fds: watchdog::fd_count() as u32,
    }
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct RingStats {
    pub(crate) inflight: u32,
    pub(crate) retained: u32,
    pub(crate) watched: u32,
    pub(crate) arenas: u32,
    pub(crate) ready_refs: u32,
    pub(crate) connections: u32,
    pub(crate) fds: u32,
}

fn connection_count(rt: &RuntimeState) -> u32 {
    let net: u32 = rt.servers.values().map(|server| server.count).sum();
    let http: u32 = rt
        .http_servers
        .values()
        .map(|server| server.connection_count())
        .sum();
    net.saturating_add(http)
}

/// `op_core_wake` — wake the driving loop after a JS continuation queued work
/// that no reactor completion will signal (a settled handler's response).
#[op2(fast)]
pub(crate) fn op_core_wake(state: &mut OpState) {
    state.borrow::<RuntimeState>().reactor.wake();
}

/// `op_core_entry` — the main module's absolute URL (recorded by `Runtime::run`),
/// or an empty string before it runs. `serve({ threads: N })` reads it to spawn
/// `N` worker runtimes of the same module, so the handler can be built in each
/// worker's own isolate (a closure cannot cross isolates).
#[op2]
#[string]
pub(crate) fn op_core_entry(state: &mut OpState) -> String {
    state
        .borrow::<RuntimeState>()
        .entry
        .clone()
        .unwrap_or_default()
}

/// `op_core_program` — the running executable's file stem, or an empty string when
/// it cannot be read. A compiled bundle names its configuration section after
/// this, so the runtime never carries a particular program's name.
#[op2]
#[string]
pub(crate) fn op_core_program() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_default()
}

/// `op_core_transform_jsx` — transform JSX for callers outside the module
/// loader (for example, an app that serves `.jsx` to a browser). `import_source`
/// selects the automatic-runtime module; an empty value keeps `rt:ui`.
#[op2]
#[string]
pub(crate) fn op_core_transform_jsx(
    #[string] source: String,
    #[string] name: String,
    #[string] import_source: String,
) -> Result<String, io::Error> {
    let import_source = if import_source.is_empty() {
        "rt:ui"
    } else {
        import_source.as_str()
    };
    crate::engine::loader::transform_jsx_with(&source, Path::new(&name), import_source)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
}

/// Process-global registry of shared buffers, keyed by a name.
///
/// A `SharedArrayBuffer`'s backing store is process-shared memory, and V8's
/// `SharedRef<BackingStore>` is a refcounted handle to it. Publishing that handle
/// under a key lets **another isolate in the same process** — a worker runtime —
/// construct its own `SharedArrayBuffer` over the *same* memory. That is how
/// "shared buffers from the first moment" crosses workers: one allocation, one
/// `Atomics`-visible memory, a view in each isolate.
pub(crate) fn shared_buffers() -> &'static Mutex<HashMap<String, v8::SharedRef<v8::BackingStore>>> {
    static REG: OnceLock<Mutex<HashMap<String, v8::SharedRef<v8::BackingStore>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `op_shared_buffer_share` — publish `value` (a `SharedArrayBuffer`) under
/// `key` so any runtime in this process can view the same shared memory.
#[op2(fast)]
pub(crate) fn op_shared_buffer_share<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    #[string] key: String,
    value: v8::Local<'s, v8::Value>,
) -> Result<(), io::Error> {
    let _ = &state;
    let sab: v8::Local<v8::SharedArrayBuffer> = value.try_into().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "op_shared_buffer_share: expects a SharedArrayBuffer",
        )
    })?;
    let store = sab.get_backing_store();
    let _ = scope;
    shared_buffers().lock().unwrap().insert(key, store);
    Ok(())
}

/// `op_shared_buffer_view` — a `SharedArrayBuffer` over the memory published
/// under `key` by any runtime in this process. Errors if nothing is published.
#[op2]
pub(crate) fn op_shared_buffer_view<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    #[string] key: String,
) -> Result<v8::Local<'s, v8::Value>, io::Error> {
    let _ = &state;
    let store = shared_buffers().lock().unwrap().get(&key).cloned();
    let store = store.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("op_shared_buffer_view: no shared buffer named {key:?}"),
        )
    })?;
    let sab = v8::SharedArrayBuffer::with_backing_store(scope, &store);
    Ok(sab.cast())
}
