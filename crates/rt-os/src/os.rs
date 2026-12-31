//! [`OsRuntime`] — the per-thread owner of every OS watcher.

use std::collections::HashMap;
use std::io;
use std::os::unix::io::RawFd;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_ring::{ArenaId, Completion, Op, OpId, Reactor};
use rt_signals::{CellId, Signals, Source};

use crate::child::{Child, ExitStatus, SpawnSummary, Stash};
use crate::metrics::{Metrics, MetricsCells, MetricsSource};
use crate::pipe::Stream;
use crate::proc::{self, PidWaiter, ProcState, ProcWatch};
use crate::signal::{self, SignalWatch};
use crate::spawn::SpawnSpec;
use crate::time::TimeSignal;

/// Every OS watcher for one runtime thread.
///
/// It borrows the embedding runtime's `Arc<Reactor>`: on each
/// [`tick`](Self::tick) it reaps the ring once, maps the completions it owns
/// onto `Signals::set`, then polls its pure sources (timers and metrics). One
/// tick ⇒ one `op_sig_drain` ⇒ one effect flush (CONTRACTS §4).
pub struct OsRuntime {
    reactor: Arc<Reactor>,
    timers: Vec<TimeSignal>,
    signals: Vec<SignalWatch>,
    /// `OpId` of a parked `eventfd` read → index into `signals`.
    signal_ops: HashMap<OpId, usize>,
    procs: Vec<ProcWatch>,
    waiter: Option<PidWaiter>,
    /// Live child processes, keyed by the handle handed to JS.
    children: HashMap<u32, Child>,
    next_child: u32,
    /// Completions a child op drained but another op owns (see [`Stash`]).
    stash: Stash,
    metrics: Option<MetricsSource>,
    metrics_handle: Arc<Metrics>,
    /// Reused completion buffer; the drain path allocates nothing after warm-up.
    scratch: Vec<Completion>,
}

impl OsRuntime {
    /// Create the OS layer over `reactor`.
    pub fn new(reactor: Arc<Reactor>) -> Self {
        Self {
            reactor,
            timers: Vec::new(),
            signals: Vec::new(),
            signal_ops: HashMap::new(),
            procs: Vec::new(),
            waiter: None,
            children: HashMap::new(),
            next_child: 1,
            stash: Stash::new(),
            metrics: None,
            metrics_handle: Arc::new(Metrics::new()),
            scratch: Vec::new(),
        }
    }

    /// The reactor this layer drives.
    pub fn reactor(&self) -> &Arc<Reactor> {
        &self.reactor
    }

    /// The shared metrics counters a runtime bumps (connections, cell count).
    pub fn metrics_handle(&self) -> Arc<Metrics> {
        Arc::clone(&self.metrics_handle)
    }

    // -- watchers ----------------------------------------------------------

    /// `timeSignal(ms)`: allocate a fresh tick cell. The cell holds a `u64`
    /// tick count.
    ///
    /// # Panics
    ///
    /// Panics if `interval` is zero (a timer with no interval never progresses).
    pub fn time_signal(&mut self, signals: &mut Signals, interval: Duration) -> CellId {
        let cell = signals.alloc(0u64);
        self.timers
            .push(TimeSignal::new(cell, interval, Instant::now()));
        cell
    }

    /// [`time_signal`](Self::time_signal) taking milliseconds, for the `op_os_*`
    /// boundary.
    ///
    /// # Panics
    ///
    /// Panics if `ms` is zero.
    pub fn time_signal_ms(&mut self, signals: &mut Signals, ms: u64) -> CellId {
        self.time_signal(signals, Duration::from_millis(ms))
    }

    /// `onSignal(signo)`: claim `signo` process-wide, park an `eventfd` read on
    /// the ring, and return the cell whose `u64` counts deliveries.
    pub fn on_signal(&mut self, signals: &mut Signals, signo: i32) -> io::Result<CellId> {
        let source = signal::open(signo)?;
        // Each watch parks its read straight into its own one-slot arena.
        let arena = self.reactor.register_plain_arena(signal::EVENTFD_LEN, 1)?;
        let cell = signals.alloc(0u64);
        let op = signal::arm(&self.reactor, source.fd(), arena)?;
        let idx = self.signals.len();
        self.signals.push(SignalWatch::new(cell, source, arena, op));
        self.signal_ops.insert(op, idx);
        Ok(cell)
    }

    /// `procSignal(pid)`: open a `pidfd` and return the cell whose
    /// [`ProcState`] becomes [`Exited`](ProcState::Exited) when the process does.
    pub fn proc_signal(&mut self, signals: &mut Signals, pid: i32) -> io::Result<CellId> {
        let pidfd = proc::pidfd_open(pid)?;
        let cell = signals.alloc(ProcState::Running);
        let exited = Arc::new(AtomicBool::new(false));

        if self.waiter.is_none() {
            match PidWaiter::new(Arc::clone(&self.reactor)) {
                Ok(w) => self.waiter = Some(w),
                Err(e) => {
                    // SAFETY: the waiter rejected the fd before owning it.
                    unsafe { libc::close(pidfd) };
                    return Err(e);
                }
            }
        }

        if let Err(e) = self
            .waiter
            .as_ref()
            .expect("waiter installed above")
            .watch(pidfd, Arc::clone(&exited))
        {
            // SAFETY: `watch` failed to register `pidfd`, so no thread owns it.
            unsafe { libc::close(pidfd) };
            return Err(e);
        }

        self.procs.push(ProcWatch::new(pid, cell, exited));
        Ok(cell)
    }

    /// `metrics()`: allocate the four metric cells once and return them.
    pub fn metrics(&mut self, signals: &mut Signals) -> MetricsCells {
        if let Some(source) = &self.metrics {
            return source.cells();
        }
        let cells = MetricsCells {
            connections: signals.alloc(0u64),
            in_flight_ops: signals.alloc(0u64),
            cells: signals.alloc(0u64),
            ticks: signals.alloc(0u64),
        };
        self.metrics = Some(MetricsSource::new(
            cells,
            Arc::clone(&self.metrics_handle),
            Arc::clone(&self.reactor),
        ));
        cells
    }

    /// Whether no OS watcher or child process needs the loop.
    pub fn is_idle(&self) -> bool {
        self.timers.is_empty()
            && self.signals.is_empty()
            && self.procs.is_empty()
            && self.children.is_empty()
    }

    /// Drop the watcher bound to `cell` (scope disposal). Returns whether one
    /// was found.
    ///
    /// A `procSignal` watcher cannot be torn out of the waiter's `epoll` set
    /// mid-flight without racing the waiter thread, so its flag is dropped and
    /// its `pidfd` is closed by the waiter when the process exits or the runtime
    /// shuts down. The cell simply stops being updated.
    pub fn unwatch(&mut self, cell: CellId) -> bool {
        let before = self.timers.len() + self.signals.len() + self.procs.len();
        self.timers.retain(|t| t.cell() != cell);

        let signals_before = self.signals.len();
        for watch in self.signals.iter().filter(|w| w.cell() == cell) {
            if let Some(op) = watch.op() {
                let _ = self.reactor.submit(Op::Cancel { target: op });
            }
        }
        self.signals.retain(|w| w.cell() != cell);
        if self.signals.len() != signals_before {
            // Indices shifted; rebuild the op → watch map from scratch.
            self.signal_ops.clear();
            for (idx, watch) in self.signals.iter().enumerate() {
                if let Some(op) = watch.op() {
                    self.signal_ops.insert(op, idx);
                }
            }
        }

        self.procs.retain(|p| p.cell() != cell);
        let after = self.timers.len() + self.signals.len() + self.procs.len();
        before != after
    }

    // -- child processes ---------------------------------------------------

    /// The shared completion stash the child ops route through.
    pub fn stash(&self) -> Stash {
        self.stash.clone()
    }

    /// Open a `pidfd` for `pid` and return the flag the shared waiter sets on
    /// exit. The `pidfd` itself is closed by the waiter once the child exits.
    pub fn watch_exit(&mut self, pid: i32) -> io::Result<Arc<AtomicBool>> {
        self.ensure_waiter()?;
        let pidfd = proc::pidfd_open(pid)?;
        let flag = Arc::new(AtomicBool::new(false));
        let waiter = self
            .waiter
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "rt-os: pidfd waiter missing"))?;
        if let Err(e) = waiter.watch(pidfd, Arc::clone(&flag)) {
            // SAFETY: `watch` failed to register the fd, so no thread owns it.
            unsafe { libc::close(pidfd) };
            return Err(e);
        }
        Ok(flag)
    }

    /// `spawn`: launch `spec` and register it. Returns the JS handle and the
    /// streams the parent holds.
    pub fn spawn_child(
        &mut self,
        spec: &SpawnSpec,
        buf_size: usize,
    ) -> io::Result<(u32, SpawnSummary)> {
        let mut spawned = crate::spawn::spawn(spec)?;
        let exited = self.watch_exit(spawned.pid)?;
        let child = Child::new(&mut spawned, exited, Arc::clone(&self.reactor), buf_size)?;
        let summary = child.summary();
        let handle = self.next_child;
        self.next_child = self.next_child.wrapping_add(1).max(1);
        self.children.insert(handle, child);
        Ok((handle, summary))
    }

    /// The next read for a child stream, or `None` at EOF.
    pub fn child_read(
        &mut self,
        handle: u32,
        which: Stream,
    ) -> io::Result<Option<(RawFd, ArenaId, u32, u32)>> {
        Ok(self.child_mut(handle)?.read_ticket(which))
    }

    /// Mark a child stream read as finished (EOF).
    pub fn child_finish_read(&mut self, handle: u32, which: Stream) {
        if let Some(child) = self.children.get_mut(&handle) {
            child.finish_read(which);
        }
    }

    /// The stdin write target for a child: `(fd, arena, slot_size)`.
    pub fn child_write_target(&mut self, handle: u32) -> io::Result<(RawFd, ArenaId, usize)> {
        self.child_mut(handle)?.write_target().ok_or_else(|| {
            io::Error::new(io::ErrorKind::BrokenPipe, "rt:process: stdin is not piped")
        })
    }

    /// Close a child's stdin.
    pub fn child_close_stdin(&mut self, handle: u32) -> io::Result<()> {
        self.child_mut(handle)?.close_stdin();
        Ok(())
    }

    /// Signal a child.
    pub fn child_kill(&mut self, handle: u32, signo: i32) -> io::Result<()> {
        self.child_mut(handle)?.kill(signo)
    }

    /// The data needed to await a child's exit: `(pid, exit flag, cached status)`.
    pub fn child_wait_target(
        &mut self,
        handle: u32,
    ) -> io::Result<(i32, Arc<AtomicBool>, Option<ExitStatus>)> {
        let child = self.child_mut(handle)?;
        Ok((child.pid(), child.exited(), child.status()))
    }

    /// Record a reaped status on a child.
    pub fn child_set_status(&mut self, handle: u32, status: ExitStatus) {
        if let Some(child) = self.children.get_mut(&handle) {
            child.set_status(status);
        }
    }

    fn child_mut(&mut self, handle: u32) -> io::Result<&mut Child> {
        self.children.get_mut(&handle).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("rt:process: unknown child handle {handle}"),
            )
        })
    }

    fn ensure_waiter(&mut self) -> io::Result<()> {
        if self.waiter.is_none() {
            self.waiter = Some(PidWaiter::new(Arc::clone(&self.reactor))?);
        }
        Ok(())
    }

    // -- the tick ----------------------------------------------------------

    /// Apply already-reaped ring completions, then flush process exits.
    ///
    /// Use this when the embedding loop owns the single [`Reactor::drain`] call;
    /// use [`tick`](Self::tick) when this layer should drain.
    pub fn apply(&mut self, completions: &[Completion], signals: &mut Signals) {
        let mut ready: Vec<(usize, i32)> = Vec::with_capacity(completions.len());
        for c in completions {
            match self.signal_ops.remove(&c.op) {
                Some(idx) => {
                    // Return the read's arena slot to the reactor: we never look at
                    // the bytes, so the ref is dropped immediately (zero-copy).
                    for r in self.reactor.take_refs(c.op) {
                        self.reactor.release(r);
                    }
                    ready.push((idx, c.result));
                }
                // A child read/write owns this one: park it for its awaiting op.
                None => self.stash.park(*c),
            }
        }
        for (idx, result) in ready {
            let watch = &mut self.signals[idx];
            watch.disarm();
            watch.on_completion(result, signals);
        }
        // Re-arm anything not currently parked: a delivered read, or an arm that
        // previously failed (e.g. a full submission queue). Retrying here means
        // a transient ring-full never silently stops a signal from arriving.
        for idx in 0..self.signals.len() {
            if !self.signals[idx].is_armed() && self.signals[idx].rearm(&self.reactor).is_ok() {
                if let Some(op) = self.signals[idx].op() {
                    self.signal_ops.insert(op, idx);
                }
            }
        }
        self.flush_procs(signals);
        let now = Instant::now();
        self.children.retain(|_, child| !child.retire_ready(now));
    }

    /// The once-per-tick entry point: drain the ring, apply its completions,
    /// then poll timers and metrics.
    pub fn tick(&mut self, signals: &mut Signals) {
        let mut scratch = std::mem::take(&mut self.scratch);
        self.reactor.drain(&mut scratch);
        self.apply(&scratch, signals);
        scratch.clear();
        self.scratch = scratch;

        let now = Instant::now();
        for timer in &mut self.timers {
            timer.tick_at(now, signals);
        }
        if let Some(metrics) = self.metrics.as_mut() {
            metrics.poll_at(signals);
        }
    }

    /// Publish process exits the waiter has observed.
    fn flush_procs(&mut self, signals: &mut Signals) {
        for watch in &mut self.procs {
            if let Some(state) = watch.take_exit() {
                signals.set(watch.cell(), state);
            }
        }
    }
}

impl Source for OsRuntime {
    fn poll(&mut self, signals: &mut Signals) {
        self.tick(signals);
    }
}

impl std::fmt::Debug for OsRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OsRuntime")
            .field("timers", &self.timers.len())
            .field("signals", &self.signals.len())
            .field("procs", &self.procs.len())
            .field("metrics", &self.metrics.is_some())
            .finish_non_exhaustive()
    }
}
