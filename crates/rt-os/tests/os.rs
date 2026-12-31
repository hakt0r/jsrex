//! End-to-end tests for the `rt-os` watchers, driven by a real `rt-ring`
//! reactor over a Tokio runtime.
//!
//! Each test builds the loop the embedding runtime will build: wait on the
//! reactor, then call [`OsRuntime::tick`] once. That is the batch-per-drain
//! shape of `contracts.md` §4.

use std::os::unix::process::ExitStatusExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_os::{OsRuntime, ProcState};
use rt_ring::Reactor;
use rt_signals::Signals;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
        .expect("build tokio runtime")
}

/// Wait on the reactor and tick until `done` holds or the deadline passes.
/// Returns whether `done` held.
async fn drive<F: FnMut(&Signals) -> bool>(
    os: &mut OsRuntime,
    signals: &mut Signals,
    mut done: F,
    secs: u64,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if done(signals) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        os.reactor()
            .wait(Duration::from_millis(50))
            .await
            .expect("reactor wait");
        os.tick(signals);
    }
}

#[test]
fn time_signal_fires_on_schedule() {
    let rt = runtime();
    rt.block_on(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut os = OsRuntime::new(reactor);

        let cell = os.time_signal_ms(&mut signals, 20);
        assert_eq!(signals.get::<u64>(cell).copied(), Some(0), "starts at 0");

        let ok = drive(
            &mut os,
            &mut signals,
            |s| s.get::<u64>(cell).copied().unwrap_or(0) >= 3,
            3,
        )
        .await;
        assert!(ok, "timeSignal did not tick on schedule");
        assert!(signals.get::<u64>(cell).copied().unwrap_or(0) >= 3);
    });
}

#[test]
fn proc_signal_fires_when_child_exits() {
    let rt = runtime();
    rt.block_on(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut os = OsRuntime::new(reactor);

        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 0")
            .spawn()
            .expect("spawn child");
        let pid = child.id() as i32;

        let cell = os.proc_signal(&mut signals, pid).expect("proc signal");
        assert_eq!(
            signals.get::<ProcState>(cell),
            Some(&ProcState::Running),
            "starts Running"
        );

        let ok = drive(
            &mut os,
            &mut signals,
            |s| matches!(s.get::<ProcState>(cell), Some(ProcState::Exited { .. })),
            5,
        )
        .await;
        assert!(ok, "procSignal did not fire when the child exited");
        assert_eq!(
            signals.get::<ProcState>(cell),
            Some(&ProcState::Exited { pid })
        );

        let _ = child.wait();
    });
}

#[test]
fn signal_watch_delivers_a_signal_raised_to_self() {
    let rt = runtime();
    rt.block_on(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut os = OsRuntime::new(reactor);

        let cell = os
            .on_signal(&mut signals, libc::SIGUSR1)
            .expect("on signal");
        // Raise it to this thread after the read is parked on the ring.
        unsafe { libc::raise(libc::SIGUSR1) };

        let ok = drive(
            &mut os,
            &mut signals,
            |s| s.get::<u64>(cell).copied().unwrap_or(0) >= 1,
            5,
        )
        .await;
        assert!(ok, "the signal watch did not deliver SIGUSR1");
        assert_eq!(signals.get::<u64>(cell).copied(), Some(1));
    });
}

/// The bug this module exists to prevent: a process-directed signal is handed
/// to *any* thread that does not block it. The old watcher only blocked the
/// calling thread and observed a `signalfd`, so an unblocked worker (or a
/// process-wide handler for the same signal — `rt-core`'s trace switch) took
/// the delivery instead.
///
/// The watch must therefore leave the caller's mask alone *and* still count a
/// process-directed delivery raised while an unblocked bystander is alive.
#[test]
fn process_directed_signal_reaches_the_watcher_with_an_unblocked_thread() {
    let rt = runtime();
    rt.block_on(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut os = OsRuntime::new(reactor);

        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let bystander = std::thread::spawn(move || {
            ready_tx.send(()).expect("bystander ready");
            let _ = stop_rx.recv();
        });
        ready_rx.recv().expect("bystander started");

        // SAFETY: the handler only returns; the signal number is constant.
        unsafe { libc::signal(libc::SIGUSR2, ignore as *const () as libc::sighandler_t) };

        let cell = os
            .on_signal(&mut signals, libc::SIGUSR2)
            .expect("on signal");

        // A mask-based watcher blocks the signal in this thread; a
        // process-wide one must not.
        let mut mask: libc::sigset_t = unsafe { std::mem::zeroed() };
        // SAFETY: `mask` is a valid `sigset_t` and a null set only queries.
        unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut mask) };
        // SAFETY: `mask` was just filled by `pthread_sigmask`.
        assert_eq!(
            unsafe { libc::sigismember(&mask, libc::SIGUSR2) },
            0,
            "onSignal must not block the signal in the calling thread"
        );

        // SAFETY: `getpid` cannot fail and `SIGUSR2` has a handler by now.
        unsafe { libc::kill(libc::getpid(), libc::SIGUSR2) };

        let ok = drive(
            &mut os,
            &mut signals,
            |s| s.get::<u64>(cell).copied().unwrap_or(0) >= 1,
            5,
        )
        .await;

        let _ = stop_tx.send(());
        let _ = bystander.join();
        assert!(ok, "process-directed SIGUSR2 never reached the watcher");
        assert_eq!(signals.get::<u64>(cell).copied(), Some(1));
    });
}

/// The handler bumps the count *before* writing the `eventfd`, so a tick sees
/// every delivery even when several land between two reads. A real-time signal
/// is used because the kernel queues those instead of coalescing them, which
/// makes the expected count exact.
#[test]
fn every_delivery_is_counted() {
    let rt = runtime();
    rt.block_on(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut os = OsRuntime::new(reactor);

        let signo = libc::SIGRTMIN();
        let cell = os.on_signal(&mut signals, signo).expect("on signal");
        for _ in 0..3 {
            // SAFETY: `getpid` cannot fail and the watch installed a handler.
            unsafe { libc::kill(libc::getpid(), signo) };
            std::thread::sleep(Duration::from_millis(20));
        }

        let ok = drive(
            &mut os,
            &mut signals,
            |s| s.get::<u64>(cell).copied().unwrap_or(0) >= 3,
            5,
        )
        .await;
        assert!(ok, "deliveries = {:?}", signals.get::<u64>(cell));
        assert_eq!(signals.get::<u64>(cell).copied(), Some(3));
    });
}

extern "C" fn ignore(_: libc::c_int) {}

#[test]
fn metrics_reflect_a_set_value() {
    let rt = runtime();
    rt.block_on(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut os = OsRuntime::new(reactor);

        let handle = os.metrics_handle();
        let cells = os.metrics(&mut signals);

        handle.set_connections(7);
        handle.set_cell_count(42);

        os.tick(&mut signals);

        assert_eq!(signals.get::<u64>(cells.connections), Some(&7));
        assert_eq!(signals.get::<u64>(cells.cells), Some(&42));
        assert_eq!(
            signals.get::<u64>(cells.in_flight_ops),
            Some(&0),
            "no ops in flight on an idle ring"
        );
        assert!(signals.get::<u64>(cells.ticks).copied().unwrap_or(0) >= 1);

        // A second tick with the same values must not churn a version: only
        // `ticks` moves.
        let before = signals.drain().len();
        os.tick(&mut signals);
        let updates = signals.drain();
        assert_eq!(updates.len(), 1, "only the tick counter moved");
        assert_eq!(updates[0].cell, cells.ticks);
        let _ = before;
    });
}

#[test]
fn uid_gid_and_kill_pid_match_the_os() {
    assert_eq!(rt_os::uid(), unsafe { libc::getuid() });
    assert_eq!(rt_os::gid(), unsafe { libc::getgid() });
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep");
    rt_os::kill_pid(child.id() as i32, libc::SIGKILL).expect("kill_pid");
    let status = child.wait().expect("wait sleep");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

#[test]
fn unwatch_stops_a_timer() {
    let rt = runtime();
    rt.block_on(async {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let mut os = OsRuntime::new(reactor);

        let cell = os.time_signal_ms(&mut signals, 5);
        assert!(os.unwatch(cell), "unwatch finds the timer");

        std::thread::sleep(Duration::from_millis(30));
        os.tick(&mut signals);
        assert_eq!(
            signals.get::<u64>(cell).copied(),
            Some(0),
            "an unwatched timer never ticks"
        );
    });
}
