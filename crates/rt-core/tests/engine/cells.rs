use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rt_core::Runtime;

use super::support::repo_root;

fn state_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "jsrex-engine-cells-{}-{name}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::env::set_var("JSREX_STATE_DIR", &dir);
    dir
}

/// Two runtimes in one process share one cell: a commit in the first wakes the
/// second's watcher without a timer, both handles' `cv` move to the commit, and
/// the committed value is visible.
#[test]
fn a_second_runtime_is_woken_by_the_commit_and_sees_the_same_cv() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-cells-shared");
    std::fs::create_dir_all(&dir).unwrap();
    state_dir("shared");
    let ready = dir.join("listener-ready");
    let _ = std::fs::remove_file(&ready);

    let listener = dir.join("listener.mjs");
    let listener_source = r#"
import { cells } from 'rt:cells'
import { writeFile } from 'rt:io'
const space = await cells.open({ class: 'space', id: 'acme' })
const iterator = space.watch('story:')
const pending = iterator.next()
await writeFile('__READY__', 'ready')
const { value: delta } = await pending
const added = delta.added.length
if (added !== 1) throw new Error('expected one added key, got ' + added)
if (space.cv.value !== delta.cv) throw new Error('watcher cv ' + space.cv.value + ' !== ' + delta.cv)
const value = new TextDecoder().decode(await space.get('story:home'))
if (value !== 'v1') throw new Error('second runtime saw ' + value)
console.log('cells-listener: ok')
"#
    .replace("__READY__", ready.to_str().unwrap());
    std::fs::write(&listener, listener_source).unwrap();

    let writer = dir.join("writer.mjs");
    std::fs::write(
        &writer,
        r#"
import { cells } from 'rt:cells'
const space = await cells.open({ class: 'space', id: 'acme' })
await space.put('story:home', 'v1')
const commit = await space.commit()
if (commit.cv !== 1) throw new Error('first commit cv is ' + commit.cv)
if (space.cv.value !== commit.cv) throw new Error('writer cv did not move')
"#,
    )
    .unwrap();

    let (done_tx, done_rx) = mpsc::channel();
    let listener_root = root.clone();
    let listener_entry = listener.clone();
    let listener_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&listener_root);
        let result = rt
            .run(listener_entry.to_str().unwrap())
            .map_err(|error| error.to_string());
        let _ = done_tx.send(result);
    });
    wait_for_file(&ready, Duration::from_secs(10));

    let writer_root = root.clone();
    let writer_entry = writer.clone();
    let writer_thread = std::thread::spawn(move || {
        let mut rt = Runtime::new(&writer_root);
        rt.run(writer_entry.to_str().unwrap())
            .map_err(|error| error.to_string())
    });

    writer_thread.join().unwrap().expect("writer module");
    let listener_result = done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the watcher was not woken by the other runtime's commit");
    listener_result.expect("listener module");
    listener_thread.join().unwrap();
}

/// Aborting a watch wakes a parked `op_cell_next` and lets the runtime exit
/// without a leaked waiter.
#[test]
fn aborting_a_watch_stops_it_and_lets_the_runtime_exit() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-cells-cancel");
    std::fs::create_dir_all(&dir).unwrap();
    state_dir("cancel");
    let entry = dir.join("cancel.mjs");
    std::fs::write(
        &entry,
        r#"
import { cells } from 'rt:cells'
const space = await cells.open({ class: 'space', id: 'cancel', memory: true })
const controller = new AbortController()
const iterator = space.watch('', { signal: controller.signal })
const first = iterator.next()
await space.put('a', '1')
await space.commit()
const { value: delta } = await first
if (delta.added.length !== 1) throw new Error('watch did not deliver the commit')
const pending = iterator.next()
await new Promise((resolve) => setTimeout(resolve, 10))
controller.abort()
const settled = await pending
if (!settled.done) throw new Error('watch did not stop after abort')
console.log('cells-cancel: ok')
"#,
    )
    .unwrap();

    let (done_tx, done_rx) = mpsc::channel();
    let root = root.clone();
    let entry = entry.clone();
    std::thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        let result = rt
            .run(entry.to_str().unwrap())
            .map_err(|error| error.to_string());
        let _ = done_tx.send(result);
    });
    let result = done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the aborted watch left a parked waiter");
    result.expect("cancel module");
}

/// Committing past the history cap makes the next read report the lost range so
/// the consumer can re-scan instead of silently missing deltas.
#[test]
fn a_slow_watcher_surfaces_a_gap() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-cells-gap");
    std::fs::create_dir_all(&dir).unwrap();
    state_dir("gap");
    let entry = dir.join("gap.mjs");
    std::fs::write(
        &entry,
        r#"
import { cells } from 'rt:cells'
const space = await cells.open({ class: 'space', id: 'gap', memory: true })
const iterator = space.watch('')
const first = iterator.next()
await space.put('k', '0')
await space.commit()
await first
for (let index = 1; index <= 1025; index += 1) {
  await space.put('k', String(index))
  await space.commit()
}
const gap = await iterator.next()
if (!gap.value || gap.value.gap !== true) throw new Error('expected a gap delta')
if (gap.value.from !== 2 || gap.value.to !== 2) throw new Error('wrong gap ' + gap.value.from + '-' + gap.value.to)
console.log('cells-gap: ok')
"#,
    )
    .unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("gap module should run cleanly");
}

/// The watch path must be driven by native wake, not a 0 ms timer.
#[test]
fn the_watch_path_does_not_poll_with_a_timer() {
    let source = std::fs::read_to_string(repo_root().join("js/rt/cells.js")).unwrap();
    assert!(
        !source.contains("setTimeout"),
        "rt:cells still polls with setTimeout"
    );
    assert!(
        source.contains("op_cell_next"),
        "rt:cells does not use op_cell_next"
    );
}

/// A stale fenced write rejects with a real `Error` (not `undefined`) and does
/// not mutate the cell; the current owner still writes.
#[test]
fn a_stale_fenced_write_is_an_error_and_does_not_land() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-cells-fence-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    state_dir("fence");
    let entry = dir.join("fence.mjs");
    std::fs::write(
        &entry,
        r#"
import { cells } from 'rt:cells'

const space = await cells.open({ class: 'space', id: 'fence', memory: true })
const lease = await space.lease({ owner: 'a', ttl: 5000 })
try {
  await space.put_if('k', 'stale', { owner: 'a', epoch: lease.epoch - 1 })
  throw new Error('stale fenced write was accepted')
} catch (error) {
  if (!(error instanceof Error)) throw new Error('op failure is not an Error: ' + typeof error)
}
if ((await space.get('k')) !== null) throw new Error('stale fenced write landed')
await space.put_if('k', 'fresh', lease)
const value = new TextDecoder().decode(await space.get('k'))
if (value !== 'fresh') throw new Error('owner write landed as ' + value)
console.log('cells-fence: ok')
"#,
    )
    .unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("fenced write module should run cleanly");
}

fn wait_for_file(path: &std::path::Path, deadline: Duration) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < deadline,
            "listener never signalled readiness at {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Snapshot, evict and reopen keeps committed values; an evicted handle is gone
/// from the process registry, so reopening reloads snapshot + log.
#[test]
fn snapshot_evict_and_reopen_keeps_values() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-cells-reopen");
    std::fs::create_dir_all(&dir).unwrap();
    state_dir("reopen");
    let entry = dir.join("reopen.mjs");

    std::fs::write(
        &entry,
        r#"
import { cells } from 'rt:cells'

const decode = (bytes) => (bytes === null ? null : new TextDecoder().decode(bytes))
const eq = (a, b, message) => {
  if (a !== b) throw new Error(message + ': ' + a + ' !== ' + b)
}

const first = await cells.open({ class: 'space', id: 'reopen' })
await first.put('a', '1')
eq((await first.commit()).seq, 1, 'first seq')
await first.snapshot()
await first.put('b', '2')
eq((await first.commit()).seq, 2, 'second seq')
await first.evict()

const second = await cells.open({ class: 'space', id: 'reopen' })
eq(second.seq, 2, 'reopened seq')
eq(second.cv.value, 2, 'reopened cv')
eq(decode(await second.get('a')), '1', 'value a')
eq(decode(await second.get('b')), '2', 'value b')

await second.evict()
const third = await cells.open({ class: 'space', id: 'reopen' })
eq(third.seq, 2, 'third seq')
eq(decode(await third.get('a')), '1', 'value a after replay')
console.log('cells-reopen: ok')
"#,
    )
    .unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("snapshot/evict/reopen module should run cleanly");
}
