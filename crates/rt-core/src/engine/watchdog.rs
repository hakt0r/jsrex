use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock, Weak};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use rt_ring::Reactor;

/// A loop that has not ticked for this long is stuck: a handler or an op is
/// holding the thread without yielding. Log it (and keep logging) so the
/// incident is visible in the journal even when the listener is deaf.
const STALL_MS: u64 = 3_000;
/// How often a stalled runtime re-reports.
const STALL_REPORT: Duration = Duration::from_secs(5);
/// A quiet heartbeat with the fd count, so leaks are visible before they mute.
const HEARTBEAT: Duration = Duration::from_secs(300);
/// Compare fd and ready-ref counts over this window to get a growth rate.
const LEAK_WINDOW: Duration = Duration::from_secs(60);
/// Suppress repeated leak warnings so a persistent leak does not flood the log.
const LEAK_REPORT: Duration = Duration::from_secs(300);
/// Startup spawns app workers and syncs certs, which opens descriptors on
/// purpose. Judging growth before the fleet is up reports a leak every boot.
const LEAK_WARMUP: Duration = Duration::from_secs(120);
/// Above this sustained gain the process is likely leaking descriptors. A
/// healthy server returns to its baseline between requests; the prod incident
/// gained roughly four fds a minute before it muted.
const FD_GROWTH_PER_MIN: usize = 8;
/// Consecutive windows in which `ready_refs` rose before it is called a leak.
const READY_RISE_SAMPLES: u32 = 2;
/// Sentinel for a runtime whose driving loop has not ticked yet: a one-shot
/// `Runtime::run` (the CLI, a script) never awaits `op_core_wait`, so it has no
/// heartbeat and must not be reported as a stalled server.
const NO_BEAT: u64 = u64::MAX;

static START: OnceLock<Instant> = OnceLock::new();
static MAIN: OnceLock<ThreadId> = OnceLock::new();
static LAST_BEAT: AtomicU64 = AtomicU64::new(NO_BEAT);
/// The beat the current declaration belongs to, and the absolute time at which
/// the declared block ends. Tying the declaration to its beat makes it expire on
/// the next heartbeat, so it can never mask a later stall.
static EXPECTED_BEAT: AtomicU64 = AtomicU64::new(NO_BEAT);
static EXPECTED_UNTIL: AtomicU64 = AtomicU64::new(0);
static REACTORS: OnceLock<Mutex<Vec<(String, Weak<Reactor>)>>> = OnceLock::new();
static ONCE: Once = Once::new();

/// Start the watchdog on the main runtime's thread and remember it as the loop
/// whose heartbeat matters. Later calls (worker runtimes) are no-ops.
pub(crate) fn start() {
    ONCE.call_once(|| {
        let _ = START.set(Instant::now());
        let _ = MAIN.set(std::thread::current().id());
        let _ = REACTORS.set(Mutex::new(Vec::new()));
        let _ = std::thread::Builder::new()
            .name("jsrex-watchdog".into())
            .spawn(monitor);
    });
}

/// Record a loop iteration. Only the main serving runtime counts: worker
/// runtimes must not mask a stalled listener.
pub(crate) fn beat() {
    if MAIN.get() == Some(&std::thread::current().id()) {
        LAST_BEAT.store(elapsed_ms(), Ordering::Relaxed);
    }
}

/// Declare that the loop is about to block this thread for up to `ms` inside a
/// synchronous call (an FFI `poll(2)`, say). The watchdog charges that window
/// against the beat, so a declared park is not a stall — but a block that runs
/// past the declaration still is. The declaration expires with the next beat.
pub(crate) fn expect_block(ms: u64) {
    if MAIN.get() != Some(&std::thread::current().id()) {
        return;
    }
    let beat = LAST_BEAT.load(Ordering::Acquire);
    if beat == NO_BEAT {
        return;
    }
    let until = elapsed_ms().saturating_add(ms);
    EXPECTED_UNTIL.store(until, Ordering::Release);
    EXPECTED_BEAT.store(beat, Ordering::Release);
}

/// The stall a heartbeat age represents once a declared block is accounted for.
/// Only a declaration made since the last beat applies; otherwise the age is
/// measured from the beat, exactly as before.
fn stall_age(now: u64, beat: u64, declared_beat: u64, declared_until: u64) -> u64 {
    if declared_beat == beat {
        now.saturating_sub(declared_until)
    } else {
        now.saturating_sub(beat)
    }
}

/// Track a runtime's reactor so a stall report can include its counters. The
/// label is the runtime's thread name (`jsrex` for the serving loop, `app:<host>`
/// for a worker), because a leak or a stall is only actionable once it is
/// attributable to one runtime.
pub(crate) fn register(reactor: &Arc<Reactor>) {
    if let Some(list) = REACTORS.get() {
        let label = std::thread::current().name().unwrap_or("main").to_string();
        if let Ok(mut list) = list.lock() {
            list.push((label, Arc::downgrade(reactor)));
        }
    }
}

/// The process's open descriptor count, from `/proc/self/fd`.
pub(crate) fn fd_count() -> usize {
    std::fs::read_dir("/proc/self/fd")
        .map(|dir| dir.count())
        .unwrap_or(0)
}

fn elapsed_ms() -> u64 {
    START.get().map_or(0, |s| s.elapsed().as_millis() as u64)
}

/// How often idle reactors give unused arena memory back to the OS.
const TRIM_EVERY: Duration = Duration::from_secs(15);
/// A reactor with no completion for this long is idle enough to release pooled
/// memory. A bound listener's multishot accept/recv keep `in_flight` positive
/// forever, so only the moving completion count can prove quiet.
const IDLE_BEFORE_TRIM: Duration = Duration::from_secs(5);
/// Arenas kept per geometry so the next request does not re-register.
const TRIM_KEEP: usize = 1;

fn monitor() {
    let mut leak = LeakWatch::new();
    let mut trim = IdleTrim::new();
    let mut last_stall = Instant::now() - STALL_REPORT;
    let mut last_beat_log = Instant::now();
    let mut last_trim = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = elapsed_ms();
        // Startup (cert sync, module load) is allowed to take a while.
        if now < 10_000 {
            continue;
        }
        let beat = LAST_BEAT.load(Ordering::Relaxed);
        if beat == NO_BEAT {
            continue;
        }
        let declared_beat = EXPECTED_BEAT.load(Ordering::Acquire);
        let declared_until = EXPECTED_UNTIL.load(Ordering::Acquire);
        let stalled = stall_age(now, beat, declared_beat, declared_until);
        let fds = fd_count();
        let ready_refs = ready_refs_total();
        leak.observe(fds, ready_refs);
        if stalled >= STALL_MS {
            if last_stall.elapsed() >= STALL_REPORT {
                last_stall = Instant::now();
                eprintln!(
                    "jsrex: main loop stalled {}ms fds={} reactors=[{}]",
                    stalled,
                    fds,
                    reactor_stats()
                );
            }
        } else if last_beat_log.elapsed() >= HEARTBEAT {
            last_beat_log = Instant::now();
            eprintln!(
                "jsrex: heartbeat fds={} reactors=[{}]",
                fds,
                reactor_stats()
            );
        }
        if last_trim.elapsed() >= TRIM_EVERY {
            last_trim = Instant::now();
            let freed = trim.trim_idle();
            if freed > 0 {
                eprintln!("jsrex: released {freed} idle arenas");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{stall_age, NO_BEAT};

    #[test]
    fn an_undeclared_wait_is_measured_from_the_beat() {
        assert_eq!(stall_age(5_000, 1_000, NO_BEAT, 0), 4_000);
    }

    #[test]
    fn a_declared_block_is_tolerated_until_its_deadline() {
        assert_eq!(stall_age(10_000, 1_000, 1_000, 60_000), 0);
    }

    #[test]
    fn an_overrun_past_the_declaration_is_a_stall() {
        assert_eq!(stall_age(65_000, 1_000, 1_000, 60_000), 5_000);
    }

    #[test]
    fn a_declaration_from_an_older_beat_does_not_tolerate() {
        assert_eq!(stall_age(10_000, 8_000, 1_000, 60_000), 2_000);
    }
}

struct IdleTrim {
    seen: HashMap<usize, (u64, Instant)>,
}

impl IdleTrim {
    fn new() -> Self {
        Self {
            seen: HashMap::new(),
        }
    }

    fn trim_idle(&mut self) -> usize {
        let Some(list) = REACTORS.get() else {
            return 0;
        };
        let Ok(list) = list.lock() else {
            return 0;
        };
        let now = Instant::now();
        let mut live = HashSet::new();
        let mut freed = 0;
        for (_, weak) in list.iter() {
            let Some(reactor) = Weak::upgrade(weak) else {
                continue;
            };
            let key = Arc::as_ptr(&reactor) as usize;
            live.insert(key);
            if self.idle(&reactor, key, now) {
                freed += reactor.trim_pool(TRIM_KEEP);
            }
        }
        self.seen.retain(|key, _| live.contains(key));
        freed
    }

    fn idle(&mut self, reactor: &Reactor, key: usize, now: Instant) -> bool {
        let count = reactor.completions();
        match self.seen.get_mut(&key) {
            Some((seen, at)) if *seen == count => {
                now.duration_since(*at) >= IDLE_BEFORE_TRIM && reactor.ready_refs() == 0
            }
            Some(entry) => {
                *entry = (count, now);
                false
            }
            None => {
                self.seen.insert(key, (count, now));
                false
            }
        }
    }
}

fn reactor_stats() -> String {
    let Some(list) = REACTORS.get() else {
        return String::new();
    };
    let Ok(list) = list.lock() else {
        return String::new();
    };
    list.iter()
        .filter_map(|(label, weak)| Weak::upgrade(weak).map(|reactor| (label, reactor)))
        .map(|(label, r)| {
            let arenas = r.arena_count();
            let (ext, ext_bytes) = r.external_stats();
            let shapes = if arenas > 32 {
                r.arena_shapes()
                    .iter()
                    .take(3)
                    .map(|(slot, count, live)| format!("[{slot}x{count}:{live}]"))
                    .collect::<String>()
            } else {
                String::new()
            };
            format!(
                "{{name:{},inflight:{},retained:{},watched:{},arenas:{}{},ext:{}/{},ready_refs:{}}}",
                label,
                r.in_flight(),
                r.retained_completions(),
                r.watched_ops(),
                arenas,
                shapes,
                ext,
                ext_bytes / (1024 * 1024),
                r.ready_refs()
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn ready_refs_total() -> usize {
    let Some(list) = REACTORS.get() else {
        return 0;
    };
    let Ok(list) = list.lock() else {
        return 0;
    };
    list.iter()
        .filter_map(|(_, weak)| Weak::upgrade(weak))
        .map(|r| r.ready_refs())
        .sum()
}

struct LeakWatch {
    fds: usize,
    ready_refs: usize,
    at: Instant,
    started: Instant,
    rising: u32,
    last_warn: Instant,
}

impl LeakWatch {
    fn new() -> Self {
        Self {
            fds: fd_count(),
            ready_refs: ready_refs_total(),
            at: Instant::now(),
            started: Instant::now(),
            rising: 0,
            last_warn: Instant::now() - LEAK_REPORT,
        }
    }

    fn observe(&mut self, fds: usize, ready_refs: usize) {
        let now = Instant::now();
        let window = now.duration_since(self.at);
        if window < LEAK_WINDOW {
            return;
        }
        if now.duration_since(self.started) < LEAK_WARMUP {
            self.fds = fds;
            self.ready_refs = ready_refs;
            self.at = now;
            return;
        }
        let minutes = window.as_secs_f64() / 60.0;
        let growth_per_min = fds.saturating_sub(self.fds) as f64 / minutes;
        self.rising = if ready_refs > self.ready_refs {
            self.rising.saturating_add(1)
        } else {
            0
        };
        if self.should_warn(growth_per_min, now) {
            self.last_warn = now;
            eprintln!(
                "jsrex: leak suspect fds={} fd_growth_per_min={:.0} ready_refs={} rising_samples={} reactors=[{}]",
                fds,
                growth_per_min,
                ready_refs,
                self.rising,
                reactor_stats()
            );
        }
        self.fds = fds;
        self.ready_refs = ready_refs;
        self.at = now;
    }

    fn should_warn(&self, growth_per_min: f64, now: Instant) -> bool {
        let growing_fds = growth_per_min > FD_GROWTH_PER_MIN as f64;
        let rising_refs = self.rising >= READY_RISE_SAMPLES;
        (growing_fds || rising_refs) && now.duration_since(self.last_warn) >= LEAK_REPORT
    }
}
