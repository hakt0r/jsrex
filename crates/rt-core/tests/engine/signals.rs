use std::process::Command;
use std::time::Duration;

use rt_core::Runtime;

use super::support::repo_root;

#[test]
fn runs_a_rt_signals_entry_module() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-smoke");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("entry.mjs");

    // Exercise the headline surface: `rt:signals`, `rt:std`, console and a
    // timer. Any mismatch throws, which makes `run` return `Err`.
    let source = r#"
import { signal, computed, effect, batch } from "rt:signals";
import { signal as fromStd } from "rt:std";

const a = signal(1);
const b = signal(2);
const sum = computed(() => a.value + b.value);

let flushes = 0;
const dispose = effect(() => {
  sum.value;
  flushes++;
});

const before = flushes;
batch(() => {
  a.value = 10;
  b.value = 20;
});
if (flushes - before !== 1) throw new Error("batch must flush exactly once");
if (sum.value !== 30) throw new Error("computed is wrong: " + sum.value);
dispose();

const fromStdSignal = fromStd(7);
if (fromStdSignal.value !== 7) throw new Error("rt:std re-export is broken");

console.log("engine-smoke: ok, sum =", sum.value);
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("engine smoke module should run cleanly");
}

/// The batch-per-drain loop (contracts.md §4): a ring completion lands in a cell,
/// `__jsrexTick` does one `op_ring_drain` + one `op_sig_drain`, and `__applyBatch`
/// writes the cell's value onto the bound signal inside a single `batch()`.
#[test]
fn one_ring_drain_applies_as_one_batch() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-loop");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("loop.mjs");

    // A 2ms ring timeout completes with `-ETIME`; after waiting, one tick drains
    // it, binds the cell to a signal, and applies the batch.
    let source = r#"
import { signal, effect } from "rt:signals";

const [, cell] = Deno.core.ops.op_ring_timeout(2);
const bound = signal(0);
globalThis.__registerCell(cell, bound);

let flushes = 0;
const stop = effect(() => { bound.value; flushes++; });
const before = flushes;

await new Promise((resolve) => setTimeout(resolve, 40));
globalThis.__jsrexTick();

if (bound.value >= 0 || Number.isNaN(bound.value)) {
  throw new Error("ring completion was not applied: " + bound.value);
}
if (flushes - before !== 1) {
  throw new Error("one drain must flush exactly once, got " + (flushes - before));
}
stop();
console.log("engine-loop: ok, cell =", bound.value);
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("batch-per-drain module should run cleanly");
}

/// Binding a reactive resource that calls `op_sig_watch` must not throw. That op
/// is a pure-JS registration (there is no native handler); the bootstrap must
/// intercept it and return, not fall through to the native op table.
#[test]
fn file_signal_binds_without_throwing() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-watch");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("watched.txt");
    std::fs::write(&file, "one").unwrap();
    let entry = dir.join("watch.mjs");

    let source = format!(
        r#"
import {{ fileSignal, envSignal }} from "rt:std";

const sig = fileSignal({file:?});
if (sig == null) throw new Error("fileSignal returned null");
if (typeof sig.value === "undefined") throw new Error("fileSignal did not return a signal");

// envSignal also registers through op_sig_watch.
const env = envSignal("JSREX_WATCH_TEST");
if (env == null) throw new Error("envSignal returned null");

console.log("engine-watch: ok");
"#,
        file = file.to_str().unwrap(),
    );
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("a resource that calls op_sig_watch must bind without throwing");
}

/// A numeric signal advances across ticks: `timeSignal` writes a `u64` cell that
/// the tick polls, and `__applyBatch` reads it back with the cheap numeric read.
#[test]
fn numeric_signal_advances_across_ticks() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-timer");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("timer.mjs");

    let source = r#"
import { timeSignal, effect } from "rt:std";

const t = timeSignal(1);
let flushes = 0;
const stop = effect(() => { t.value; flushes++; });
const startFlushes = flushes;

const start = Date.now();
while (Date.now() - start < 3000 && t.value < 3) {
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 5));
}
stop();

if (!(t.value >= 3)) {
  throw new Error("timeSignal did not advance: " + t.value);
}
if (flushes <= startFlushes) {
  throw new Error("timeSignal updates never flushed effects");
}
console.log("engine-timer: ok, ticks =", t.value);
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("timeSignal should advance across ticks");
}

/// A rich `fileSignal` cell updates live: the file is created after the watch is
/// armed, the tick reloads it, and `__applyBatch` fetches the bytes with
/// `op_sig_cell_fetch` — inside a single effect flush.
#[test]
fn file_signal_updates_live_in_one_flush() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-filesignal");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("live.txt");
    let _ = std::fs::remove_file(&file);
    let entry = dir.join("filesignal.mjs");

    let source = format!(
        r#"
import {{ fileSignal, effect }} from "rt:std";

const sig = fileSignal({file:?});
let flushes = 0;
const stop = effect(() => {{ sig.value; flushes++; }});

const start = Date.now();
let sawUpdate = false;
while (Date.now() - start < 4000) {{
  const before = flushes;
  globalThis.__jsrexTick();
  const delta = flushes - before;
  const v = sig.value;
  if (v != null && typeof v !== "number") {{
    if (delta !== 1) throw new Error("update did not flush exactly once: " + delta);
    const text = new TextDecoder().decode(v);
    if (text !== "live-update") throw new Error("fileSignal value = " + JSON.stringify(text));
    sawUpdate = true;
    break;
  }}
  await new Promise((r) => setTimeout(r, 5));
}}
stop();

if (!sawUpdate) throw new Error("fileSignal never observed the new file");
console.log("engine-filesignal: ok");
"#,
        file = file.to_str().unwrap(),
    );
    std::fs::write(&entry, source).unwrap();

    // Create the watched file a moment after the runtime arms its watch.
    let writer = file.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(&writer, "live-update").unwrap();
    });

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("fileSignal should pick up the created file");
    thread.join().unwrap();
}

/// A watched file that *changes* reaches the signal through the real loop: the
/// inotify source is ring-armed, so `op_core_wait` wakes on the change instead of
/// polling, and the update lands within a bounded number of ticks.
#[test]
fn file_signal_change_updates_within_bounded_ticks() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-filesignal-change");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("watched.txt");
    std::fs::write(&file, "before").unwrap();
    let entry = dir.join("change.mjs");

    let source = format!(
        r#"
import {{ fileSignal }} from "rt:std";

const sig = fileSignal({file:?});
const decoder = new TextDecoder();
const text = () => {{
  const value = sig.value;
  return value == null || typeof value === "number" ? null : decoder.decode(value);
}};

const original = globalThis.__jsrexTick;
let ticks = 0;
globalThis.__jsrexTick = () => {{ ticks++; original(); }};

const deadline = Date.now() + 4000;
while (Date.now() < deadline && text() !== "after") {{
  await new Promise((r) => setTimeout(r, 5));
}}
globalThis.__jsrexTick = original;
sig.dispose();

if (text() !== "after") throw new Error("fileSignal value = " + JSON.stringify(text()));
if (ticks > 200) throw new Error("change took " + ticks + " ticks");
console.log("engine-filesignal-change: ok, ticks =", ticks);
"#,
        file = file.to_str().unwrap(),
    );
    std::fs::write(&entry, source).unwrap();

    let writer = file.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(&writer, "after").unwrap();
    });

    let mut rt = Runtime::new(&root);
    rt.run_auto(entry.to_str().unwrap())
        .expect("fileSignal should observe the changed file");
    thread.join().unwrap();
}

/// `procSignal`: spawn a child, let it exit, and assert the signal flips to
/// `{ pid }`.
#[test]
fn proc_signal_flips_when_child_exits() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-proc");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("proc.mjs");

    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg("sleep 0.4")
        .spawn()
        .expect("spawn child");
    let pid = child.id() as i32;

    let source = format!(
        r#"
import {{ procSignal }} from "rt:std";

const p = procSignal({pid});
const start = Date.now();
while (Date.now() - start < 5000 && p.value == null) {{
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 5));
}}
if (p.value == null) throw new Error("procSignal never fired for pid {pid}");
if (p.value.pid !== {pid}) throw new Error("procSignal value = " + JSON.stringify(p.value));
console.log("engine-proc: ok");
"#,
        pid = pid,
    );
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("procSignal module should run cleanly");

    let _ = child.wait();
}

/// `onSignal`: raise `SIGUSR1` to the runtime thread and assert the signal's
/// value advances. The runtime installs a process-wide handler, so the signal
/// needs no thread mask — which is the point: a mask only ever covered the
/// thread that happened to call `onSignal`.
#[test]
fn on_signal_advances_when_the_signal_is_raised() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-signal");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("signal.mjs");

    let tid = unsafe { libc::pthread_self() };
    let killer = Killer::new(std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(800));
        unsafe {
            libc::pthread_kill(tid, libc::SIGUSR1);
        }
    }));

    let source = r#"
import { onSignal, SIG } from "rt:std";

const s = onSignal(SIG.SIGUSR1);
const start = Date.now();
while (Date.now() - start < 5000 && s.value < 1) {
  globalThis.__jsrexTick();
  await new Promise((r) => setTimeout(r, 5));
}
if (!(s.value >= 1)) throw new Error("onSignal never advanced: " + s.value);
console.log("engine-signal: ok, deliveries =", s.value);
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("onSignal module should run cleanly");
    drop(killer);
}

/// Joins the signalling thread on every exit path, including a panic. A killer
/// that outlives the test thread can have its `pthread_t` reused by another
/// test, and the next `pthread_kill` then takes the process down with the
/// default action.
struct Killer(Option<std::thread::JoinHandle<()>>);

impl Killer {
    fn new(handle: std::thread::JoinHandle<()>) -> Self {
        Self(Some(handle))
    }
}

impl Drop for Killer {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let _ = handle.join();
        }
    }
}
