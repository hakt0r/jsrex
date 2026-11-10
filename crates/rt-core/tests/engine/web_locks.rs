use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rt_core::Runtime;

use super::support::{js_string, repo_root, run_bounded, PRELUDE};

#[test]
fn a_waiter_acquires_after_the_holder_releases() {
    run_pair("web-locks-fifo", "a-held", HOLDER_JS, WAITER_JS);
}

#[test]
fn shared_holders_coexist_and_exclude_an_exclusive_waiter() {
    run_bounded("web-locks-shared", SHARED_JS);
}

#[test]
fn if_available_reports_null_when_held() {
    run_bounded("web-locks-if-available", IF_AVAILABLE_JS);
}

#[test]
fn abort_rejects_the_waiter_and_the_next_request_proceeds() {
    run_bounded("web-locks-abort", ABORT_JS);
}

#[test]
fn a_rejected_callback_releases_the_lock() {
    run_bounded("web-locks-reject", REJECT_JS);
}

#[test]
fn query_reports_held_and_pending_requests() {
    run_bounded("web-locks-query", QUERY_JS);
}

fn run_pair(tag: &str, gate: &str, first: &str, second: &str) {
    let dir = unique_dir(tag);
    let dir_js = js_string(dir.to_str().expect("temp dir is utf-8"));
    let root = repo_root();
    let first_entry = write_module(&dir, "first.mjs", &first.replace("__DIR__", &dir_js));
    let second_entry = write_module(&dir, "second.mjs", &second.replace("__DIR__", &dir_js));

    let (sender, receiver) = mpsc::channel();
    spawn(&root, &first_entry, 0, &sender);
    wait_for(&dir.join(gate), Duration::from_secs(20));
    spawn(&root, &second_entry, 1, &sender);

    let mut results: [Option<Result<(), String>>; 2] = [None, None];
    for _ in 0..2 {
        match receiver.recv_timeout(Duration::from_secs(60)) {
            Ok((index, result)) => results[index] = Some(result),
            Err(error) => panic!("{tag}: runtimes did not finish: {error}"),
        }
    }
    for (index, result) in results.into_iter().enumerate() {
        match result {
            Some(Ok(())) => {}
            Some(Err(message)) => panic!("{tag}: runtime {index} failed: {message}"),
            None => panic!("{tag}: runtime {index} did not report"),
        }
    }
}

fn spawn(
    root: &Path,
    entry: &Path,
    index: usize,
    sender: &mpsc::Sender<(usize, Result<(), String>)>,
) {
    let root = root.to_path_buf();
    let entry = entry.to_path_buf();
    let sender = sender.clone();
    thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        let result = rt
            .run(entry.to_str().unwrap_or_default())
            .map_err(|error| error.to_string());
        let _ = sender.send((index, result));
    });
}

fn write_module(dir: &Path, name: &str, body: &str) -> PathBuf {
    let entry = dir.join(name);
    std::fs::write(&entry, format!("{PRELUDE}{body}")).expect("write module");
    entry
}

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("jsrex-engine-{tag}-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn wait_for(path: &Path, timeout: Duration) {
    let start = Instant::now();
    while !path.exists() {
        if start.elapsed() > timeout {
            panic!("timed out waiting for {}", path.display());
        }
        thread::sleep(Duration::from_millis(10));
    }
}

const HOLDER_JS: &str = r#"
import { writeFile } from 'rt:io'

const dir = __DIR__
await navigator.locks.request('cross-runtime-fifo', async () => {
  await writeFile(dir + '/a-held', '1')
  await new Promise((resolve) => setTimeout(resolve, 300))
  await writeFile(dir + '/a-released', '1')
})
"#;

const WAITER_JS: &str = r#"
import { readFile, writeFile } from 'rt:io'

const dir = __DIR__
await navigator.locks.request('cross-runtime-fifo', async () => {
  const released = await readFile(dir + '/a-released', { encoding: 'utf8' }).then(
    () => true,
    () => false,
  )
  if (!released) throw new Error('the waiter acquired before the holder released')
  await writeFile(dir + '/b-acquired', '1')
})
"#;

const SHARED_JS: &str = r#"
const events = []

let holderAStarted
const aStarted = new Promise((resolve) => { holderAStarted = resolve })
let releaseA
const aDone = new Promise((resolve) => { releaseA = resolve })
const a = navigator.locks.request('shared-lock', { mode: 'shared' }, async () => {
  holderAStarted()
  await aDone
  events.push('a-done')
})

let holderBStarted
const bStarted = new Promise((resolve) => { holderBStarted = resolve })
let releaseB
const bDone = new Promise((resolve) => { releaseB = resolve })
const b = navigator.locks.request('shared-lock', { mode: 'shared' }, async () => {
  holderBStarted()
  await bDone
  events.push('b-done')
})

await Promise.all([aStarted, bStarted])
eq(events.length, 0, 'both shared callbacks are still running')

const exclusive = navigator.locks.request('shared-lock', () => events.push('exclusive'))
await new Promise((resolve) => setTimeout(resolve, 25))
eq(events.includes('exclusive'), false, 'the exclusive request waits for both shared holders')

releaseA()
await new Promise((resolve) => setTimeout(resolve, 25))
eq(events.includes('exclusive'), false, 'the exclusive request still waits for the second holder')

releaseB()
await Promise.all([a, b, exclusive])
eq(events.join(','), 'a-done,b-done,exclusive', 'the exclusive holder runs after the shared holders')
"#;

const IF_AVAILABLE_JS: &str = r#"
let holderStarted
const started = new Promise((resolve) => { holderStarted = resolve })
let release
const holder = navigator.locks.request('if-available-lock', () => {
  holderStarted()
  return new Promise((resolve) => { release = resolve })
})
await started

let seen = 'unset'
const result = await navigator.locks.request('if-available-lock', { ifAvailable: true }, (lock) => {
  seen = lock
  return 'ran'
})
eq(seen, null, 'an unavailable ifAvailable callback receives null')
eq(result, 'ran', 'the callback still runs with null')

release()
await holder

const granted = await navigator.locks.request('if-available-lock', { ifAvailable: true }, (lock) => lock?.name)
eq(granted, 'if-available-lock', 'ifAvailable grants once the lock is free')
"#;

const ABORT_JS: &str = r#"
let holderStarted
const started = new Promise((resolve) => { holderStarted = resolve })
let release
const holder = navigator.locks.request('abort-lock', () => {
  holderStarted()
  return new Promise((resolve) => { release = resolve })
})
await started

const controller = new AbortController()
const waiter = navigator.locks.request('abort-lock', { signal: controller.signal }, () => 'never')
await new Promise((resolve) => setTimeout(resolve, 25))

const queued = await navigator.locks.query()
ok(queued.pending.some((item) => item.name === 'abort-lock'), 'the waiter is queued before the abort')

controller.abort()
const error = await waiter.then(() => null, (reason) => reason)
eq(error?.name, 'AbortError', 'the aborted waiter rejects with AbortError')

const next = navigator.locks.request('abort-lock', () => 'next')
await new Promise((resolve) => setTimeout(resolve, 25))
release()
eq(await next, 'next', 'the next request proceeds after the abort')
await holder
"#;

const REJECT_JS: &str = r#"
const failure = new Error('callback failed')

const thrown = await navigator.locks.request('reject-lock', () => { throw failure }).then(
  () => null,
  (error) => error,
)
eq(thrown, failure, 'a synchronous throw propagates')

const rejected = await navigator.locks.request('reject-lock', async () => { throw failure }).then(
  () => null,
  (error) => error,
)
eq(rejected, failure, 'an asynchronous rejection propagates')

const reacquired = await navigator.locks.request('reject-lock', () => 'ok')
eq(reacquired, 'ok', 'the lock is released after a rejection')
"#;

const QUERY_JS: &str = r#"
let holderStarted
const started = new Promise((resolve) => { holderStarted = resolve })
let release
const holder = navigator.locks.request('query-lock', { mode: 'shared' }, () => {
  holderStarted()
  return new Promise((resolve) => { release = resolve })
})
await started

const waiting = navigator.locks.request('query-lock', () => 'waited')
await new Promise((resolve) => setTimeout(resolve, 25))

const report = await navigator.locks.query()
const held = report.held.filter((item) => item.name === 'query-lock')
const pending = report.pending.filter((item) => item.name === 'query-lock')
eq(held.length, 1, 'query reports the holder')
eq(held[0].mode, 'shared', 'query reports the holder mode')
ok(typeof held[0].clientId === 'string' && held[0].clientId.length > 0, 'query reports a client id')
eq(pending.length, 1, 'query reports the queued request')
eq(pending[0].mode, 'exclusive', 'query reports the pending mode')

release()
await holder
eq(await waiting, 'waited', 'the queued request runs')

const after = await navigator.locks.query()
eq(after.held.filter((item) => item.name === 'query-lock').length, 0, 'query drops the released holder')
eq(after.pending.filter((item) => item.name === 'query-lock').length, 0, 'query drops the granted waiter')
"#;
