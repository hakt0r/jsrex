use rt_core::Runtime;

use super::support::repo_root;

/// A signal shared across worker runtimes: two independent runtimes (each its own
/// isolate, reactor and OS thread) open the same `sharedSignal` name; a write in
/// one is observed by an `effect` in the other, and — because the shared registry
/// is mirrored into the update buffer inside a single `op_sig_drain` — the two
/// cells changed in one drain produce exactly one effect flush (`contracts.md` §4).
#[test]
fn shared_signal_crosses_runtimes_in_one_batch() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-shared");
    std::fs::create_dir_all(&dir).unwrap();
    let tag = format!("jsrex-shared-{}", std::process::id());
    let s1 = format!("{tag}-s1");
    let s2 = format!("{tag}-s2");
    let b_ready = dir.join("b-ready.txt");
    let a_done = dir.join("a-done.txt");
    let observed = dir.join("observed.txt");
    for path in [&b_ready, &a_done, &observed] {
        let _ = std::fs::remove_file(path);
    }

    let writer_entry = dir.join("writer.mjs");
    std::fs::write(
        &writer_entry,
        format!(
            r#"
import {{ sharedSignal }} from 'rt:signals'
import {{ readFile, writeFile }} from 'rt:io'

const as_null = () => null
const read_text = (path) => readFile(path).then((bytes) => new TextDecoder().decode(bytes)).catch(as_null)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const s1 = sharedSignal({s1:?}, 0)
const s2 = sharedSignal({s2:?}, 0)

const deadline = Date.now() + 8000
while ((await read_text({b_ready:?})) !== 'ready') {{
  if (Date.now() > deadline) throw new Error('observer never became ready')
  await sleep(5)
}}

s1.value = 11
s2.value = 22
await writeFile({a_done:?}, 'done')
"#,
            s1 = s1,
            s2 = s2,
            b_ready = b_ready.to_str().unwrap(),
            a_done = a_done.to_str().unwrap(),
        ),
    )
    .unwrap();

    let observer_entry = dir.join("observer.mjs");
    std::fs::write(
        &observer_entry,
        format!(
            r#"
import {{ sharedSignal, effect }} from 'rt:signals'
import {{ readFile, writeFile }} from 'rt:io'

const as_null = () => null
const read_text = (path) => readFile(path).then((bytes) => new TextDecoder().decode(bytes)).catch(as_null)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const s1 = sharedSignal({s1:?}, 0)
const s2 = sharedSignal({s2:?}, 0)

let flushes = 0
const stop = effect(() => {{ s1.value; s2.value; flushes++ }})

await writeFile({b_ready:?}, 'ready')

const deadline = Date.now() + 8000
while ((await read_text({a_done:?})) !== 'done') {{
  if (Date.now() > deadline) throw new Error('writer never finished')
  await sleep(5)
}}

const before = flushes
globalThis.__jsrexTick()
const delta = flushes - before
if (delta !== 1) throw new Error('one drain must flush exactly once, got ' + delta)
if (s1.value !== 11 || s2.value !== 22) throw new Error('shared values not observed: ' + s1.value + ',' + s2.value)
stop()
await writeFile({observed:?}, s1.value + ',' + s2.value + ',' + delta)
"#,
            s1 = s1,
            s2 = s2,
            b_ready = b_ready.to_str().unwrap(),
            a_done = a_done.to_str().unwrap(),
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

    writer
        .join()
        .expect("writer thread")
        .expect("writer module should run cleanly");
    observer
        .join()
        .expect("observer thread")
        .expect("observer should observe the shared write in one batch");

    let seen = std::fs::read_to_string(&observed).expect("observer wrote its result");
    assert_eq!(seen, "11,22,1", "both shared cells, one flush");
}

/// A shared signal may carry a byte string: a `Uint8Array` write in one runtime is
/// mirrored into the other's `Uint8Array` on its tick, not widened to a scalar.
/// The payload lives in the bus segment, so both runtimes get a view over the
/// same `SharedArrayBuffer` at the same frame offset — a copy would not.
#[test]
fn a_bytes_shared_signal_carries_its_payload_across_runtimes() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-shared-bytes");
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("jsrex-shared-bytes-{}", std::process::id());
    let ready = dir.join("ready.txt");
    let done = dir.join("done.txt");
    let writer_offset = dir.join("writer-offset.txt");
    let observed = dir.join("bytes.txt");
    for path in [&ready, &done, &writer_offset, &observed] {
        let _ = std::fs::remove_file(path);
    }

    let writer_entry = dir.join("bytes-writer.mjs");
    std::fs::write(
        &writer_entry,
        format!(
            r#"
import {{ sharedSignal }} from 'rt:signals'
import {{ busArena }} from 'rt:bus'
import {{ readFile, writeFile }} from 'rt:io'

const as_null = () => null
const read_text = (path) => readFile(path).then((bytes) => new TextDecoder().decode(bytes)).catch(as_null)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const s = sharedSignal({name:?}, new Uint8Array([0]))
const deadline = Date.now() + 8000
while ((await read_text({ready:?})) !== 'ready') {{
  if (Date.now() > deadline) throw new Error('observer never became ready')
  await sleep(5)
}}

s.value = new Uint8Array([1, 2, 3, 4])
await globalThis.__jsrexTick()
const view = s.value
const ok = view instanceof Uint8Array &&
  view.buffer instanceof SharedArrayBuffer &&
  view.buffer === busArena() &&
  Array.from(view).join(',') === '1,2,3,4'
await writeFile({writer_offset:?}, ok ? String(view.byteOffset) : 'bad')
await writeFile({done:?}, 'done')
"#,
            name = name,
            ready = ready.to_str().unwrap(),
            writer_offset = writer_offset.to_str().unwrap(),
            done = done.to_str().unwrap(),
        ),
    )
    .unwrap();

    let observer_entry = dir.join("bytes-observer.mjs");
    std::fs::write(
        &observer_entry,
        format!(
            r#"
import {{ sharedSignal }} from 'rt:signals'
import {{ busArena }} from 'rt:bus'
import {{ readFile, writeFile }} from 'rt:io'

const as_null = () => null
const read_text = (path) => readFile(path).then((bytes) => new TextDecoder().decode(bytes)).catch(as_null)
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const s = sharedSignal({name:?}, new Uint8Array([0]))
await writeFile({ready:?}, 'ready')
const deadline = Date.now() + 8000
while ((await read_text({done:?})) !== 'done') {{
  if (Date.now() > deadline) throw new Error('writer never finished')
  await sleep(5)
}}

await globalThis.__jsrexTick()
const bytes = s.value
const ok = bytes instanceof Uint8Array &&
  bytes.buffer instanceof SharedArrayBuffer &&
  bytes.buffer === busArena() &&
  Array.from(bytes).join(',') === '1,2,3,4'
await writeFile({observed:?}, ok ? 'ok:' + bytes.byteOffset : 'bad:' + Object.prototype.toString.call(bytes))
"#,
            name = name,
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

    writer
        .join()
        .expect("writer thread")
        .expect("writer module runs");
    observer
        .join()
        .expect("observer thread")
        .expect("observer module runs");

    let seen = std::fs::read_to_string(&observed).expect("observer wrote its result");
    assert_eq!(
        seen.split(':').next(),
        Some("ok"),
        "the byte payload crossed runtimes intact"
    );
    let writer = std::fs::read_to_string(&writer_offset).expect("writer wrote its frame offset");
    let writer = writer.parse::<u32>().expect("the writer saw a frame view");
    let observer = seen
        .split(':')
        .nth(1)
        .and_then(|offset| offset.parse::<u32>().ok())
        .expect("the observer saw a frame view");
    assert!(writer > 0, "a frame offset lives inside the segment");
    assert_eq!(
        writer, observer,
        "both runtimes address the same block; a copy would have offset zero"
    );
}
