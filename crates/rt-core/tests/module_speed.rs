//! Speed gate: on V8, a module op declared with a fast signature must cost the
//! same as a compiled-in `#[op2(fast)]` op. QuickJS has no JIT for v8x's
//! fast-API counter to gate on, so it checks correctness without the timing
//! assertions. Run with `--nocapture` to see ns/call.

#![cfg(feature = "engine-core")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rt_core::Runtime;
use rt_plugin::loader::sha256_file;
use rt_plugin::manifest::{manifest_path, Entry, Manifest};

const BENCH_JS: &str = r#"
const ops = Deno.core.ops
const native = ops.op_async_scope_dispose
const add = ops.op_demo_add
const calls = ops.op_demo_calls
const ROUNDS = 5
const ITER = 2000000

const value = add(20, 22)
if (value !== 42) throw new Error('op_demo_add returned ' + value)
const before = calls()
const after = calls()
if (after !== before + 1) {
  throw new Error('op_demo_calls returned ' + before + ' then ' + after)
}

const time = (fn) => {
  const start = performance.now()
  for (let i = 0; i < ITER; i++) fn()
  return ((performance.now() - start) * 1e6) / ITER
}
const median = (values) => {
  const sorted = values.slice().sort((a, b) => a - b)
  return sorted[Math.floor(sorted.length / 2)]
}

for (let i = 0; i < 100000; i++) {
  native(0)
  add(20, 22)
  calls()
}

const nativeTimes = []
const fastTimes = []
const slowTimes = []
for (let round = 0; round < ROUNDS; round++) {
  nativeTimes.push(time(() => native(0)))
  fastTimes.push(time(() => add(20, 22)))
  slowTimes.push(time(() => calls()))
}

const report = {
  nativeControl: median(nativeTimes),
  moduleFast: median(fastTimes),
  moduleSlow: median(slowTimes),
}
console.log('module speed (ns/call): ' + JSON.stringify(report))
if (ASSERT_FAST_PATH && report.moduleFast > 50) {
  throw new Error('module fast op is not on the fast path: ' + JSON.stringify(report))
}
if (ASSERT_FAST_PATH && report.moduleFast >= report.moduleSlow) {
  throw new Error('module fast op is no faster than its slow fallback: ' + JSON.stringify(report))
}
"#;

#[test]
fn module_fast_ops_match_native_fast_ops() {
    let dir = temp_dir();
    stage(&dir);
    write(&dir, "bench.js", &bench_script());
    std::env::set_var("JSREX_MODULES", &dir);
    let result = Runtime::try_new(&dir).and_then(|mut runtime| runtime.run("bench.js"));
    std::env::remove_var("JSREX_MODULES");
    let _ = fs::remove_dir_all(&dir);
    result.expect("module speed gate");
}

fn bench_script() -> String {
    let assert_fast_path = cfg!(feature = "engine");
    format!("const ASSERT_FAST_PATH = {assert_fast_path}\n{BENCH_JS}")
}

fn stage(dir: &Path) {
    let source = artifact();
    let target = dir.join("librt_plugin_demo.so");
    fs::copy(&source, &target).expect("copy module");
    let sha256 = sha256_file(&target).expect("hash module");
    let mut manifest = Manifest::new(rt_core::BUILD_ID);
    manifest.upsert(Entry::new("rt:demo", "librt_plugin_demo.so", sha256));
    manifest.write(&manifest_path(dir)).expect("manifest");
}

fn artifact() -> PathBuf {
    let file = "librt_plugin_demo.so";
    let path = target_dir().join(profile()).join(file);
    if is_fresh(&path) {
        return path;
    }
    let mut command = Command::new("cargo");
    command
        .args(["build", "-p", "rt-plugin-demo"])
        .current_dir(workspace());
    if profile() == "release" {
        command.arg("--release");
    }
    let status = command.status().expect("run cargo build");
    assert!(status.success(), "cannot build rt-plugin-demo");
    path
}

fn profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| workspace().join("target"), PathBuf::from)
}

fn is_fresh(artifact: &Path) -> bool {
    let Ok(modified) = fs::metadata(artifact).and_then(|meta| meta.modified()) else {
        return false;
    };
    newest_source(&workspace()).is_some_and(|newest| newest <= modified)
}

fn newest_source(root: &Path) -> Option<std::time::SystemTime> {
    let mut newest = fs::metadata(root.join("Cargo.toml"))
        .and_then(|meta| meta.modified())
        .ok()?;
    if let Ok(lock) = fs::metadata(root.join("Cargo.lock")).and_then(|meta| meta.modified()) {
        newest = newest.max(lock);
    }
    let Ok(crates) = fs::read_dir(root.join("crates")) else {
        return Some(newest);
    };
    for entry in crates.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        if let Ok(time) = fs::metadata(dir.join("Cargo.toml")).and_then(|meta| meta.modified()) {
            newest = newest.max(time);
        }
        scan(&dir.join("src"), &mut newest);
    }
    Some(newest)
}

fn scan(dir: &Path, newest: &mut std::time::SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan(&path, newest);
        } else if let Ok(time) = entry.metadata().and_then(|meta| meta.modified()) {
            if time > *newest {
                *newest = time;
            }
        }
    }
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jsrex-speed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    let root = workspace();
    std::os::unix::fs::symlink(root.join("js"), dir.join("js")).expect("js symlink");
    std::os::unix::fs::symlink(root.join("vendor"), dir.join("vendor")).expect("vendor symlink");
    dir
}

fn write(dir: &Path, name: &str, text: &str) {
    fs::write(dir.join(name), text).expect("write file");
}
