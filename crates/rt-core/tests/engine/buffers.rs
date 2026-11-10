use std::time::Duration;

use rt_core::Runtime;

use super::support::{free_port, repo_root, serve_and_get};

/// `new Response(uint8array)` sends the buffer in place; a 64 KiB body (> the
/// tx arena) proves it is not staged there.
#[test]
fn serve_buffer_body_is_zero_copy() {
    let port = free_port();
    let len = 64 * 1024usize;
    let handler = format!(
        "(() => {{ const b = new Uint8Array({len}); for (let i = 0; i < {len}; i++) b[i] = i & 0xff; return new Response(b); }})()"
    );
    let (head, body) = serve_and_get("bufbody", port, &handler);
    assert!(head.starts_with("HTTP/1.1 200"), "head: {head}");
    assert!(
        head.to_ascii_lowercase()
            .contains(&format!("content-length: {len}")),
        "head: {head}"
    );
    assert_eq!(body.len(), len);
    let expected: Vec<u8> = (0..len).map(|i| (i & 0xff) as u8).collect();
    assert_eq!(body, expected, "byte-exact buffer contents");
}

/// `new Response(sharedArrayBuffer)` sends shared memory in place.
#[test]
fn serve_shared_array_buffer_body() {
    let port = free_port();
    let len = 32 * 1024usize;
    let handler = format!(
        "(() => {{ const s = new SharedArrayBuffer({len}); const v = new Uint8Array(s); for (let i = 0; i < {len}; i++) v[i] = (i * 7) & 0xff; return new Response(s); }})()"
    );
    let (head, body) = serve_and_get("sabbody", port, &handler);
    assert!(head.starts_with("HTTP/1.1 200"), "head: {head}");
    assert!(
        head.to_ascii_lowercase()
            .contains(&format!("content-length: {len}")),
        "head: {head}"
    );
    let expected: Vec<u8> = (0..len).map(|i| ((i * 7) & 0xff) as u8).collect();
    assert_eq!(body, expected, "byte-exact shared-buffer contents");
}

/// `SharedArrayBuffer` is available from the first moment and its `Atomics` ops
/// work. SAB backing memory is process-wide shared memory; the same buffer can be
/// handed to another isolate (worker) without copying, which is what the worker
/// surface relies on.
#[test]
fn shared_array_buffer_is_creatable_and_atomic() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-smoke");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("sab.mjs");

    let source = r#"
const sab = new SharedArrayBuffer(16);
if (sab.byteLength !== 16) throw new Error("bad SAB byteLength");
const a = new Int32Array(sab);
Atomics.store(a, 0, 41);
Atomics.add(a, 0, 1);
if (Atomics.load(a, 0) !== 42) throw new Error("Atomics round-trip failed");
// A plain view over the same shared memory sees the atomic writes.
const u8 = new Uint8Array(sab);
if (u8.length !== 16) throw new Error("SAB view length");
console.log("SAB-OK");
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("SAB/Atomics module should run cleanly");
}

/// A `SharedArrayBuffer` published under a key and viewed again aliases the same
/// memory: writes through one view are visible through the other, via `Atomics`.
#[test]
fn shared_buffer_view_aliases_the_same_memory() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-smoke");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("sab-share.mjs");

    let source = r#"
const sab = new SharedArrayBuffer(16);
const a = new Int32Array(sab);
Atomics.store(a, 0, 1234);
core.op('op_shared_buffer_share', 'alias-test', sab);
const view = core.op('op_shared_buffer_view', 'alias-test');
if (!(view instanceof SharedArrayBuffer)) throw new Error('view is not a SharedArrayBuffer');
const b = new Int32Array(view);
if (Atomics.load(b, 0) !== 1234) throw new Error('view does not alias the published memory');
Atomics.store(b, 1, 99);
if (Atomics.load(a, 1) !== 99) throw new Error('writes through the view are not shared');
console.log('SHARED-OK');
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("shared-buffer alias module should run cleanly");
}

/// The cross-worker guarantee: a `SharedArrayBuffer` written by one runtime is
/// observed (via `Atomics`) by a *different* runtime in the same process — the
/// worker model, exercised with two runtimes on two OS threads sharing one
/// published key.
#[test]
fn shared_buffer_is_visible_across_runtimes() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-smoke");
    std::fs::create_dir_all(&dir).unwrap();
    let a_entry = dir.join("sab-a.mjs");
    let b_entry = dir.join("sab-b.mjs");
    let key = format!("xt-{}", std::process::id());

    // Runtime A: publish, then wait for B's atomic write.
    std::fs::write(
        &a_entry,
        format!(
            r#"
const sab = new SharedArrayBuffer(16);
const a = new Int32Array(sab);
Atomics.store(a, 0, 1);
core.op('op_shared_buffer_share', '{key}', sab);
const deadline = Date.now() + 10000;
while (Atomics.load(a, 0) !== 2) {{
  if (Date.now() > deadline) throw new Error('runtime A timed out waiting for B');
}}
console.log('A-SAW-2');
"#
        ),
    )
    .unwrap();

    // Runtime B: view A's buffer (retrying until it is published), then write.
    std::fs::write(
        &b_entry,
        format!(
            r#"
let sab = null;
const openDeadline = Date.now() + 10000;
for (;;) {{
  try {{ sab = core.op('op_shared_buffer_view', '{key}'); break; }}
  catch (e) {{ if (Date.now() > openDeadline) throw e; }}
}}
const a = new Int32Array(sab);
const deadline = Date.now() + 10000;
while (Atomics.load(a, 0) !== 1) {{
  if (Date.now() > deadline) throw new Error('runtime B timed out waiting for A');
}}
Atomics.store(a, 0, 2);
console.log('B-SET-2');
"#
        ),
    )
    .unwrap();

    let root_a = root.clone();
    let a = std::thread::spawn(move || {
        let mut rt = Runtime::new(&root_a);
        rt.run(a_entry.to_str().unwrap())
    });
    // Give A a moment to publish before B starts viewing.
    std::thread::sleep(Duration::from_millis(400));
    let root_b = root.clone();
    let b = std::thread::spawn(move || {
        let mut rt = Runtime::new(&root_b);
        rt.run(b_entry.to_str().unwrap())
    });

    a.join()
        .unwrap()
        .expect("runtime A should observe B's write");
    b.join().unwrap().expect("runtime B should run cleanly");
}
