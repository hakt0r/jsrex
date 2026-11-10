//! End-to-end module test: a real `.so` registers its ops and a missing module
//! fails through the ordinary `core.op` path.
//!
//! The artifacts are built on demand because this is the one test that must
//! exercise the dynamic linker, not an in-process table.

#![cfg(feature = "engine-core")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rt_core::{Runtime, RuntimeOptions};
use rt_plugin::loader::sha256_file;
use rt_plugin::manifest::{manifest_path, Entry, Manifest};

const INSTALLED_JS: &str = r#"
const sum = core.op('op_demo_add', 20, 22)
if (sum !== 42) throw new Error('op_demo_add returned ' + sum)
const greeting = core.op('op_demo_greeting', 'world')
if (greeting !== 'hello, world') throw new Error('greeting returned ' + greeting)
const calls = core.op('op_demo_calls')
if (typeof calls !== 'number') throw new Error('calls was not a number')
const probe = core.op('op_systemd_probe')
if (typeof probe !== 'boolean') throw new Error('probe was not a boolean')
const info = core.op('op_secret_info', '')
if (!info || typeof info !== 'object' || !Array.isArray(info.plugins)) {
  throw new Error('secret info was malformed: ' + JSON.stringify(info))
}
const lib = core.op('op_ffi_dlopen', 'libc.so.6')
if (typeof lib !== 'number') throw new Error('op_ffi_dlopen returned ' + lib)
core.op('op_ffi_close', lib)
const html = core.op('op_ui_ssr', {
  Element: { tag: 'p', attrs: [], children: [{ Text: 'hi' }] },
})
if (html !== '<p>hi</p>') throw new Error('op_ui_ssr returned ' + html)
const echoed = core.op('op_demo_echo', new Uint8Array([1, 2, 3]))
if (!(echoed instanceof Uint8Array) || echoed.length !== 3 || echoed[2] !== 3) {
  throw new Error('op_demo_echo did not round-trip a buffer')
}
let started = Date.now()
const ms = await core.op('op_demo_delay', 30)
const elapsed = Date.now() - started
if (ms !== 30) throw new Error('op_demo_delay resolved with ' + ms)
if (elapsed < 25) throw new Error('op_demo_delay resolved too early: ' + elapsed)
let handled = false
try {
  core.op('op_ffi_read', 0n, 4)
} catch (error) {
  handled = String(error).includes('null pointer handle')
}
if (!handled) throw new Error('op_ffi_read did not decode a BigInt handle')
const authProbe = await core.op('op_auth_probe')
if (typeof authProbe !== 'boolean') throw new Error('op_auth_probe did not resolve to a boolean')
"#;

const MISSING_JS: &str = r#"
let threw = false
try {
  core.op('op_demo_add', 1, 2)
} catch (error) {
  threw = String(error).includes('unknown op')
}
if (!threw) throw new Error('a missing module op did not throw')
"#;

const ALLOWLIST_JS: &str = r#"
const sum = core.op('op_demo_add', 20, 22)
if (sum !== 42) throw new Error('the allowed module did not run')
let threw = false
try {
  core.op('op_secret_info', '')
} catch (error) {
  threw = String(error).includes('unknown op')
}
if (!threw) throw new Error('an unlisted module op ran')
"#;

static ALLOWLIST: &[(&str, &[u8])] = &[(rt_core::MODULE_ALLOWLIST, b"rt:demo\n")];

const SKIPPED_JS: &str = r#"
const sum = core.op('op_demo_add', 20, 22)
if (sum !== 42) throw new Error('the installed module did not load')
let threw = false
try {
  core.op('op_ghost_ping')
} catch (error) {
  threw = String(error).includes('unknown op')
}
if (!threw) throw new Error('a skipped module op did not throw')
"#;

#[test]
fn modules_register_and_absence_throws() {
    let installed = temp_dir("installed");
    stage(
        &installed,
        "rt-plugin-demo",
        "librt_plugin_demo.so",
        "rt:demo",
    );
    stage(&installed, "rt-systemd", "librt_systemd.so", "rt:systemd");
    stage(&installed, "rt-secrets", "librt_secrets.so", "rt:secrets");
    stage(&installed, "rt-ffi", "librt_ffi.so", "rt:ffi");
    stage(&installed, "rt-ui", "librt_ui.so", "rt:ui");
    stage(&installed, "rt-auth", "librt_auth.so", "rt:auth");
    write(&installed, "main.js", INSTALLED_JS);
    std::env::set_var("JSREX_MODULES", &installed);
    Runtime::try_new(&installed)
        .and_then(|mut runtime| runtime.run("main.js"))
        .expect("installed module ops");

    let empty = temp_dir("empty");
    write(&empty, "main.js", MISSING_JS);
    std::env::set_var("JSREX_MODULES", &empty);
    Runtime::try_new(&empty)
        .and_then(|mut runtime| runtime.run("main.js"))
        .expect("missing module throws");

    write(&installed, "allow.js", ALLOWLIST_JS);
    std::env::set_var("JSREX_MODULES", &installed);
    let assets = rt_core::Assets::EMPTY.with_extra(ALLOWLIST);
    let options = RuntimeOptions::new(&installed).assets(assets);
    Runtime::with_options(options)
        .and_then(|mut runtime| runtime.run("allow.js"))
        .expect("allowlist gates modules");

    std::env::remove_var("JSREX_MODULES");
    let _ = fs::remove_dir_all(&installed);
    let _ = fs::remove_dir_all(&empty);
}

#[test]
fn a_missing_module_file_is_skipped() {
    let dir = temp_dir("skipped");
    stage(&dir, "rt-plugin-demo", "librt_plugin_demo.so", "rt:demo");
    let path = manifest_path(&dir);
    let mut manifest = Manifest::read(&path).expect("manifest");
    manifest
        .entries
        .push(Entry::new("rt:ghost", "librt_ghost.so", "0000"));
    manifest.write(&path).expect("write manifest");
    write(&dir, "main.js", SKIPPED_JS);
    Runtime::with_options(RuntimeOptions::new(&dir).modules(&dir))
        .and_then(|mut runtime| runtime.run("main.js"))
        .expect("a skipped module must not abort startup");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn duplicate_op_names_are_rejected() {
    let dir = temp_dir("duplicate");
    stage(&dir, "rt-plugin-demo", "librt_plugin_demo.so", "rt:demo");
    let copy = dir.join("librt_plugin_demo_copy.so");
    fs::copy(dir.join("librt_plugin_demo.so"), &copy).expect("copy module");
    let sha256 = sha256_file(&copy).expect("hash module");
    let path = manifest_path(&dir);
    let mut manifest = Manifest::read(&path).expect("manifest");
    manifest
        .entries
        .push(Entry::new("rt:demo", "librt_plugin_demo_copy.so", sha256));
    manifest.write(&path).expect("write manifest");
    let error = Runtime::with_options(RuntimeOptions::new(&dir).modules(&dir))
        .err()
        .expect("duplicate ops must be an error, not a panic");
    assert!(
        error.to_string().contains("duplicate op"),
        "unexpected error: {error}"
    );
    let _ = fs::remove_dir_all(&dir);
}

fn stage(dir: &Path, package: &str, file: &str, specifier: &str) {
    let source = artifact(package, file);
    let target = dir.join(file);
    fs::copy(&source, &target).expect("copy module");
    let sha256 = sha256_file(&target).expect("hash module");
    let path = manifest_path(dir);
    let mut manifest = if path.exists() {
        Manifest::read(&path).expect("manifest")
    } else {
        Manifest::new(rt_core::BUILD_ID)
    };
    manifest.upsert(Entry::new(specifier, file, sha256));
    manifest.write(&path).expect("write manifest");
}

fn artifact(package: &str, file: &str) -> PathBuf {
    let path = target_dir().join(profile()).join(file);
    let featured = package == "rt-ui";
    if !featured && is_fresh(&path) {
        return path;
    }
    let mut command = Command::new("cargo");
    command
        .args(["build", "-p", package])
        .env("JREX_BUILD_ID", rt_core::BUILD_ID)
        .current_dir(workspace());
    if featured {
        command.args(["--features", "plugin"]);
    }
    if profile() == "release" {
        command.arg("--release");
    }
    let status = command.status().expect("run cargo build");
    assert!(status.success(), "cannot build {package}");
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

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jsrex-modules-{name}"));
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
