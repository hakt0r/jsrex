use std::sync::OnceLock;

use rt_core::Runtime;

use super::support::repo_root;

const BUS: &str = "jsrex-engine-bus-test";
const TOPIC_WAKE: &str = "jsrex-engine-bus-wake";
const TOPIC_CROSS: &str = "jsrex-engine-bus-cross";

#[used]
#[link_section = ".init_array"]
static SELECT_TEST_SEGMENT: extern "C" fn() = select_test_segment;

// WHY: a process joins at most one bus by name, and this binary boots runtimes
// from many test threads at once. Naming the segment before `main` keeps the
// bus tests off the production `default` segment even when a byte-signal test
// asks for a bus first.
extern "C" fn select_test_segment() {
    let Ok(name) = std::ffi::CString::new(BUS) else {
        return;
    };
    // SAFETY: `.init_array` entries run before `main`, while the process is
    // single-threaded; both strings are NUL-terminated and `overwrite` is set.
    unsafe { libc::setenv(c"JSREX_BUS".as_ptr(), name.as_ptr(), 1) };
}

/// Point this process at a fresh test segment, then unlink its name: the object
/// lives only as long as the mapping, so a run leaves nothing in `/dev/shm`.
fn fresh_bus() {
    static READY: OnceLock<()> = OnceLock::new();
    READY.get_or_init(|| {
        let _ = rt_bus::remove(BUS);
        rt_bus::open(BUS).expect("the engine test bus opens");
        let _ = rt_bus::remove(BUS);
    });
}

/// One runtime publishes and subscribes: the arrival is a view over the bus
/// arena (no copy), delivered on the tick, byte-exact. `run_auto` is the real
/// loop (`jsrex run`), so this also proves a subscriber keeps the loop alive.
#[test]
fn bus_delivers_arena_views_on_the_tick() {
    fresh_bus();
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-bus");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("bus.mjs");

    let source = r#"
import { publish, subscribe, unsubscribe, busArena } from "rt:bus";
import { effect } from "rt:signals";

const arrivals = subscribe("engine-bus-topic");
const seen = [];
effect(() => {
  for (const view of arrivals.value) {
    seen.push({ shared: view.buffer === busArena(), bytes: Array.from(view) });
  }
});

const delivered = publish("engine-bus-topic", new Uint8Array([1, 2, 3]));
if (delivered !== 1) throw new Error("expected one subscriber, got " + delivered);

const deadline = Date.now() + 2000;
while (seen.length === 0 && Date.now() < deadline) {
  await new Promise((resolve) => setTimeout(resolve, 10));
}
if (seen.length !== 1) throw new Error("expected one arrival, got " + JSON.stringify(seen));
if (!seen[0].shared) throw new Error("the arrival must alias the bus arena");
if (seen[0].bytes.join(",") !== "1,2,3") throw new Error("bad payload: " + seen[0].bytes);

unsubscribe("engine-bus-topic");
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run_auto(entry.to_str().unwrap())
        .expect("bus module should run cleanly");
}

/// A payload larger than one frame is rejected; publishing with no subscriber
/// reaches nobody. Both are synchronous, so no tick is needed.
#[test]
fn bus_rejects_oversized_payloads_and_reports_reach() {
    fresh_bus();
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-bus-limits");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("limits.mjs");

    let source = r#"
import { publish } from "rt:bus";

if (publish("engine-bus-nobody", "hello") !== 0) throw new Error("nobody is listening");

let rejected = false;
try {
  publish("engine-bus-nobody", new Uint8Array(1_048_577));
} catch (error) {
  rejected = error instanceof RangeError;
}
if (!rejected) throw new Error("an oversized payload must be rejected");
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("bus limits module should run cleanly");
}

/// A subscriber-only runtime keeps its own loop alive and drains the arrival
/// with no JS timer: the membership is a readiness source, not a pin.
#[test]
fn a_subscriber_keeps_its_loop_alive_until_the_arrival() {
    fresh_bus();
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-bus-wake");
    std::fs::create_dir_all(&dir).unwrap();
    let topic = TOPIC_WAKE;
    let ready = dir.join("wake-ready.txt");
    let observed = dir.join("wake-observed.txt");
    for path in [&ready, &observed] {
        let _ = std::fs::remove_file(path);
    }

    let publisher_entry = dir.join("wake-publisher.mjs");
    std::fs::write(
        &publisher_entry,
        format!(
            r#"
import {{ publish, close }} from 'rt:bus'
import {{ readFile, writeFile }} from 'rt:io'

const as_null = () => null
const read_text = (path) => readFile(path).then((bytes) => new TextDecoder().decode(bytes)).catch(as_null)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const deadline = Date.now() + 5000
while ((await read_text({ready:?})) !== 'ready') {{
  if (Date.now() > deadline) throw new Error('subscriber never became ready')
  await sleep(5)
}}

publish({topic:?}, new Uint8Array([7, 8, 9]))
close()
"#,
            topic = topic,
            ready = ready.to_str().unwrap(),
        ),
    )
    .unwrap();

    let subscriber_entry = dir.join("wake-subscriber.mjs");
    std::fs::write(
        &subscriber_entry,
        format!(
            r#"
import {{ subscribe, unsubscribe }} from 'rt:bus'
import {{ effect }} from 'rt:signals'
import {{ writeFile }} from 'rt:io'

const arrivals = subscribe({topic:?})
const seen = []
effect(() => {{
  for (const view of arrivals.value) seen.push(Array.from(view).join(','))
}})
await writeFile({ready:?}, 'ready')

const deadline = Date.now() + 5000
while (seen.length === 0 && Date.now() < deadline) {{
  await new Promise((resolve) => setTimeout(resolve, 20))
}}

unsubscribe({topic:?})
await writeFile({observed:?}, seen.join(';'))
"#,
            topic = topic,
            ready = ready.to_str().unwrap(),
            observed = observed.to_str().unwrap(),
        ),
    )
    .unwrap();

    let subscriber_root = root.clone();
    let subscriber = std::thread::spawn(move || {
        let mut rt = Runtime::new(&subscriber_root);
        rt.run_auto(subscriber_entry.to_str().unwrap())
    });
    let publisher = std::thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        rt.run(publisher_entry.to_str().unwrap())
    });

    publisher
        .join()
        .expect("publisher thread")
        .expect("publisher runs");
    subscriber
        .join()
        .expect("subscriber thread")
        .expect("subscriber drains and goes idle");

    let seen = std::fs::read_to_string(&observed).expect("subscriber wrote its result");
    assert_eq!(seen, "7,8,9", "the arrival woke the subscriber's loop");
}

/// A publish in one runtime is a view in another: two isolates in one process,
/// one slot, no copy. Modeled on the shared-signal cross-runtime test.
#[test]
fn a_publish_crosses_runtimes_as_one_shared_frame() {
    fresh_bus();
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-bus-cross");
    std::fs::create_dir_all(&dir).unwrap();
    let topic = TOPIC_CROSS;
    let ready = dir.join("bus-ready.txt");
    let done = dir.join("bus-done.txt");
    let observed = dir.join("bus-observed.txt");
    for path in [&ready, &done, &observed] {
        let _ = std::fs::remove_file(path);
    }

    let writer_entry = dir.join("bus-writer.mjs");
    std::fs::write(
        &writer_entry,
        format!(
            r#"
import {{ publish, close }} from 'rt:bus'
import {{ readFile, writeFile }} from 'rt:io'

const as_null = () => null
const read_text = (path) => readFile(path).then((bytes) => new TextDecoder().decode(bytes)).catch(as_null)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const deadline = Date.now() + 8000
while ((await read_text({ready:?})) !== 'ready') {{
  if (Date.now() > deadline) throw new Error('observer never became ready')
  await sleep(5)
}}

publish({topic:?}, new Uint8Array([9, 8, 7, 6]))
close()
await writeFile({done:?}, 'done')
"#,
            topic = topic,
            ready = ready.to_str().unwrap(),
            done = done.to_str().unwrap(),
        ),
    )
    .unwrap();

    let observer_entry = dir.join("bus-observer.mjs");
    std::fs::write(
        &observer_entry,
        format!(
            r#"
import {{ subscribe, unsubscribe, busArena }} from 'rt:bus'
import {{ effect }} from 'rt:signals'
import {{ readFile, writeFile }} from 'rt:io'

const as_null = () => null
const read_text = (path) => readFile(path).then((bytes) => new TextDecoder().decode(bytes)).catch(as_null)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const arrivals = subscribe({topic:?})
const seen = []
effect(() => {{
  for (const view of arrivals.value) seen.push({{ shared: view.buffer === busArena(), bytes: Array.from(view).join(',') }})
}})

await writeFile({ready:?}, 'ready')
const deadline = Date.now() + 8000
while ((await read_text({done:?})) !== 'done') {{
  if (Date.now() > deadline) throw new Error('writer never finished')
  await sleep(5)
}}

globalThis.__jsrexTick()
const first = seen[0]
const result = seen.length === 1 && first.shared && first.bytes === '9,8,7,6'
unsubscribe({topic:?})
await writeFile({observed:?}, result ? 'ok' : 'bad:' + JSON.stringify(seen))
"#,
            topic = topic,
            ready = ready.to_str().unwrap(),
            done = done.to_str().unwrap(),
            observed = observed.to_str().unwrap(),
        ),
    )
    .unwrap();

    let observer_root = root.clone();
    let observer = std::thread::spawn(move || {
        let mut rt = Runtime::new(&observer_root);
        rt.run(observer_entry.to_str().unwrap())
    });
    let writer_root = root.clone();
    let writer = std::thread::spawn(move || {
        let mut rt = Runtime::new(&writer_root);
        rt.run(writer_entry.to_str().unwrap())
    });

    writer.join().expect("writer thread").expect("writer runs");
    observer
        .join()
        .expect("observer thread")
        .expect("observer runs");

    let seen = std::fs::read_to_string(&observed).expect("observer wrote its result");
    assert_eq!(seen, "ok", "the frame crossed runtimes without a copy");
}
