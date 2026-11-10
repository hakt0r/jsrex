use std::io::Write;
use std::net::TcpListener;
use std::time::{Duration, Instant};

use rt_core::{Runtime, RuntimeOptions};

use super::support::{free_port, js_string, module_dir, read_until, repo_root, run_bounded};

/// The `core.op` bridge, end to end: `rt:std`'s filesystem surface (async ops
/// over the ring reactor) and the FFI surface (`dlopen`/`symbol`/`call`) both go
/// through the single bridge and round-trip real values.
#[test]
fn runs_io_and_ffi_through_the_core_op_bridge() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-ops");
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("input.txt");
    std::fs::write(&input, "hello jsrex").unwrap();
    let output = dir.join("output.txt");
    let entry = dir.join("ops.mjs");

    let source = format!(
        r#"
import {{ readFile, writeFile, dlopen }} from "rt:std";

const text = await readFile({input:?}, {{ encoding: "utf8" }});
if (text !== "hello jsrex") throw new Error("readFile: " + text);

await writeFile({output:?}, "written via rt:std");
const back = await readFile({output:?}, {{ encoding: "utf8" }});
if (back !== "written via rt:std") throw new Error("writeFile: " + back);

const libc = await dlopen("libc.so.6");
const strlen = await libc.symbol("strlen", "i64(str)");
const n = await strlen.call("hello");
if (n !== 5n) throw new Error("strlen returned " + n);

console.log("engine-ops: ok, len =" , n);
"#,
        input = input.to_str().unwrap(),
        output = output.to_str().unwrap(),
    );
    std::fs::write(&entry, source).unwrap();

    let modules = module_dir("ops", &[("rt-ffi", "rt:ffi")], &[]);
    let options = RuntimeOptions::new(&root).modules(&modules);
    let mut rt = Runtime::with_options(options).expect("runtime");
    rt.run(entry.to_str().unwrap())
        .expect("io/ffi engine module should run cleanly");

    assert_eq!(
        std::fs::read_to_string(&output).unwrap(),
        "written via rt:std"
    );
}

/// A `fileSignal` value is a borrowed arena view, so `retain()` is the escape
/// hatch: the copy stays intact after the next change overwrites the slot.
#[test]
fn file_signal_retain_survives_the_next_change() {
    let dir = std::env::temp_dir().join("jsrex-engine-filesig-retain");
    let watched_dir = dir.join("watched");
    std::fs::create_dir_all(&watched_dir).unwrap();
    let watched = watched_dir.join("watched.txt");
    std::fs::write(&watched, "first").unwrap();
    let marker = dir.join("go.txt");
    let _ = std::fs::remove_file(&marker);
    let path = js_string(watched.to_str().unwrap());
    let marker_js = js_string(marker.to_str().unwrap());

    let writer = std::thread::spawn(move || {
        let start = Instant::now();
        while !marker.exists() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "writer timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(&watched, "second").unwrap();
    });

    let body = format!(
        r#"
import {{ fileSignal, writeFile }} from "rt:io";

const path = {path};
const marker = {marker_js};
const sig = fileSignal(path);
const spin = async (pred) => {{
  for (let i = 0; i < 200 && !pred(); i++) {{
    globalThis.__jsrexTick();
    await new Promise((r) => setTimeout(r, 5));
  }}
  return pred();
}};

const isFirst = () => sig.value instanceof Uint8Array && decode(sig.value) === "first";
if (!(await spin(isFirst))) throw new Error("initial value never arrived");
const held = sig.value.retain();

await writeFile(marker, "go");
const isSecond = () => sig.value instanceof Uint8Array && decode(sig.value) === "second";
if (!(await spin(isSecond))) {{
  const seen = sig.value instanceof Uint8Array ? decode(sig.value) : String(sig.value);
  throw new Error("second value never arrived; saw " + seen);
}}
eq(decode(held), "first", "retained value was overwritten");
console.log("filesig-retain: ok");
"#,
        path = path,
        marker_js = marker_js,
    );
    run_bounded("filesig-retain", &body);
    writer.join().expect("file writer");
}

/// `unwatch` and scope disposal both drop the native watcher, so later changes
/// no longer reach the signal, for files and environment variables alike.
#[test]
fn unwatch_and_scope_disposal_stop_watchers() {
    let dir = std::env::temp_dir().join("jsrex-engine-filesig-dispose");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("watched.txt");
    std::fs::write(&path, "one").unwrap();
    let path = js_string(path.to_str().unwrap());

    let body = format!(
        r#"
import {{ fileSignal, envSignal, writeFile }} from "rt:io";
import {{ unwatch }} from "rt:os";
import {{ scope }} from "rt:async";

const path = {path};
const sig = fileSignal(path);
const spin = async (pred) => {{
  for (let i = 0; i < 200 && !pred(); i++) {{
    globalThis.__jsrexTick();
    await new Promise((r) => setTimeout(r, 5));
  }}
  return pred();
}};
const settle = async (n) => {{
  for (let i = 0; i < n; i++) {{
    globalThis.__jsrexTick();
    await new Promise((r) => setTimeout(r, 5));
  }}
}};

const isOne = () => sig.value instanceof Uint8Array && decode(sig.value) === "one";
if (!(await spin(isOne))) throw new Error("initial value never arrived");
ok(unwatch(sig) === true, "file watcher was not found");
ok(unwatch(sig) === false, "file watcher was not removed");

await writeFile(path, "two");
await settle(50);
eq(decode(sig.value), "one", "disposed file watcher still updated");

const env = envSignal("PATH");
ok(unwatch(env) === true, "env watcher was not found");
ok(unwatch(env) === false, "env watcher was not removed");

let scoped = null;
scope(null, () => {{ scoped = fileSignal(path); }});
await settle(20);
ok(!(scoped.value instanceof Uint8Array), "scope disposal left the watcher running");
console.log("filesig-dispose: ok");
"#,
        path = path,
    );
    run_bounded("filesig-dispose", &body);
}

/// `fetch` with a request body: a POST's body reaches a plain TCP server.
#[test]
fn fetch_sends_a_request_body() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-engine-fetchbody");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("fetchbody.mjs");

    let port = free_port();
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();

    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let request = read_until(&mut stream, &["payload-body"], Duration::from_secs(5));
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        request
    });

    let source = format!(
        r#"
import {{ fetch }} from "rt:std";

const res = await fetch("http://127.0.0.1:{port}/echo", {{
  method: "POST",
  headers: {{ "x-test": "body" }},
  body: "payload-body",
}});
const text = await res.text();
if (text !== "ok") throw new Error("fetch response body = " + JSON.stringify(text));
console.log("engine-fetchbody: ok");
"#,
        port = port,
    );
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap())
        .expect("fetch-with-body module should run cleanly");

    let request = server.join().unwrap();
    assert!(
        request.contains("POST /echo"),
        "not a POST to /echo:\n{request}"
    );
    assert!(
        request.contains("payload-body"),
        "request body missing:\n{request}"
    );
}
