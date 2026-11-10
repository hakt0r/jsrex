use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rt_core::{Runtime, RuntimeOptions};

/// Bound for one phase of an engine test. It is a failure bound, not an
/// expected duration: a healthy phase is milliseconds and the wait ends as
/// soon as its own readiness condition holds.
pub(crate) const BOUND: Duration = Duration::from_secs(60);

/// How long a module may outlive its own bound before the test declares a hang.
/// The JS side bounds itself with [`BOUND`]; letting the harness wait longer
/// keeps a stall reported as the module's own failure, not a harness timeout.
const GRACE: Duration = Duration::from_secs(15);

/// A port in the range the kernel does not hand out for outbound connects,
/// taken from a per-process block so concurrent test binaries cannot collide.
///
/// A bare bind-to-zero races under parallel tests: the OS can hand two tests the
/// same just-released port, an ephemeral port can be taken by an unrelated
/// socket's local address before the server binds it, and another test binary
/// can pick the same port between its probe and its bind. The issued set, the
/// sub-ephemeral range and the process block each remove one of those.
pub(crate) fn free_port() -> u16 {
    use std::collections::HashSet;
    use std::sync::atomic::AtomicU64;
    use std::sync::{Mutex, OnceLock};
    static ISSUED: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    const BLOCKS: u32 = 100;
    const WIDTH: u32 = 120;
    const BASE: u32 = 20_000;
    let issued = ISSUED.get_or_init(|| Mutex::new(HashSet::new()));
    let mut issued = issued.lock().unwrap();
    let block = u64::from(BASE + (std::process::id() % BLOCKS) * WIDTH);
    for _ in 0..WIDTH {
        let port = (block + NEXT.fetch_add(1, Ordering::Relaxed) % u64::from(WIDTH)) as u16;
        if issued.contains(&port) || TcpListener::bind(("127.0.0.1", port)).is_err() {
            continue;
        }
        issued.insert(port);
        return port;
    }
    panic!("no free port left in this process's block at {block}");
}

/// Read from `stream` until every needle has been seen, or `deadline` passes.
/// Callers set the read timeout; a timeout is a no-op, not an error.
pub(crate) fn read_until<R: Read>(stream: &mut R, needles: &[&str], deadline: Duration) -> String {
    let end = Instant::now() + deadline;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if Instant::now() >= end {
            break;
        }
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf);
                if needles.iter().all(|needle| text.contains(needle)) {
                    break;
                }
            }
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// A temp directory no other test or repeated run can share.
pub(crate) fn unique_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "jsrex-engine-{tag}-{}-{nanos}-{serial}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Wait until `port` accepts a TCP connection, or panic after `deadline`.
/// Used to sequence a client behind a server that binds asynchronously.
pub(crate) fn wait_for_port(port: u16, deadline: Duration) {
    let start = Instant::now();
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        if start.elapsed() > deadline {
            panic!("server on port {port} never came up");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// JS preamble shared by the boot-globals modules (`web.rs`, `web_rsa.rs`).
pub(crate) const PRELUDE: &str = r#"
const fail = (message) => { throw new Error(message) }
const ok = (value, message) => { if (!value) fail(message) }
const eq = (a, b, message) => { if (a !== b) fail(`${message}: ${a} !== ${b}`) }
const hex = (buffer) => Array.from(new Uint8Array(buffer)).map((b) => b.toString(16).padStart(2, '0')).join('')
const hexToBytes = (text) => new Uint8Array(text.match(/../g).map((byte) => parseInt(byte, 16)))
const utf8 = (text) => new TextEncoder().encode(text)
const decode = (buffer) => new TextDecoder().decode(buffer)
const rejection = (promise) => promise.then(() => null, (error) => error)
const throwsSync = (fn) => { try { fn(); return false } catch { return true } }
"#;

/// Boot the engine, run `body` as one module, and fail if it hangs (a past
/// regression stalled the loop, so every invocation is time-boxed).
///
/// The two engine tests' universal dependencies — Web Crypto/compression/HTML
/// and the tokenizer — are staged, because they are `rt:` modules now. A test
/// that needs anything else names it through [`run_with_modules`].
pub(crate) fn run_bounded(tag: &str, body: &str) {
    run_bounded_with(tag, body, Some(default_modules()));
}

fn default_modules() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        module_dir(
            &tag_for_binary("defaults"),
            &[("rt-web", "rt:web"), ("rt-tokenize", "rt:tokenize")],
            &[],
        )
    })
    .clone()
}

/// A staging tag that no other test *binary* uses. `engine_smoke` and
/// `https_backpressure` both call `run_bounded`, so a bare tag would have one
/// process wipe the other's staged modules mid-test.
fn tag_for_binary(tag: &str) -> String {
    let stem = std::env::current_exe()
        .ok()
        .and_then(|path| path.file_stem().map(|name| name.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let binary = stem.split('-').next().unwrap_or("engine").to_string();
    format!("{tag}-{binary}")
}

/// Same, with `rt:` modules installed for this runtime only. A test that needs a
/// capability must name it, exactly like a compiled app.
pub(crate) fn run_with_modules(tag: &str, body: &str, modules: &[(&str, &str)], features: &[&str]) {
    let dir = module_dir(tag, modules, features);
    run_bounded_with(tag, body, Some(dir));
}

fn run_bounded_with(tag: &str, body: &str, modules: Option<PathBuf>) {
    let (sender, receiver) = mpsc::channel();
    let owned_tag = tag.to_string();
    let owned_body = body.to_string();
    std::thread::spawn(move || {
        let result = run_module(&owned_tag, &owned_body, modules.as_deref());
        let _ = sender.send(result.map_err(|error| error.to_string()));
    });
    match receiver.recv_timeout(BOUND + GRACE) {
        Ok(Ok(())) => {}
        Ok(Err(message)) => panic!("{tag}: {message}"),
        Err(_) => panic!("{tag}: timed out"),
    }
}

fn run_module(
    tag: &str,
    body: &str,
    modules: Option<&std::path::Path>,
) -> Result<(), rt_core::Error> {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("entry.mjs");
    std::fs::write(&entry, format!("{PRELUDE}{body}")).unwrap();
    let options = match modules {
        Some(modules) => RuntimeOptions::new(&root).modules(modules),
        None => RuntimeOptions::new(&root),
    };
    Runtime::with_options(options)?.run(entry.to_str().unwrap())
}

pub(crate) fn repo_root() -> PathBuf {
    // .../crates/rt-core/tests/engine/mod.rs -> repo root
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

/// Stage `rt:` modules into a temporary directory the runtime can load from.
///
/// The artifacts are built on demand: `cargo test -p rt-core` does not build a
/// sibling crate's `cdylib`, and a module is only exercised as a file.
pub(crate) fn module_dir(tag: &str, modules: &[(&str, &str)], features: &[&str]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jsrex-engine-modules-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut manifest = rt_plugin::manifest::Manifest::new(rt_core::BUILD_ID);
    for (package, specifier) in modules {
        let entry = stage_module(&dir, package, specifier, features);
        manifest.upsert(entry);
    }
    let path = rt_plugin::manifest::manifest_path(&dir);
    manifest.write(&path).unwrap();
    dir
}

fn stage_module(
    dir: &std::path::Path,
    package: &str,
    specifier: &str,
    features: &[&str],
) -> rt_plugin::manifest::Entry {
    let file = format!("lib{}.so", package.replace('-', "_"));
    let artifact = artifact(package, &file, features);
    let target = dir.join(&file);
    std::fs::copy(&artifact, &target).unwrap();
    let sha256 = rt_plugin::loader::sha256_file(&target).unwrap();
    rt_plugin::manifest::Entry::new(specifier, file, sha256)
}

fn artifact(package: &str, file: &str, features: &[&str]) -> PathBuf {
    let path = target_dir().join(profile()).join(file);
    let key = (package.to_string(), features.join(","));
    static BUILT: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashSet<(String, String)>>,
    > = std::sync::OnceLock::new();
    let mut built = BUILT
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
        .lock()
        .unwrap();
    if built.contains(&key) {
        return path;
    }
    if !features.is_empty() || !is_fresh(&path) {
        build(package, features);
    }
    built.insert(key);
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
    std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| repo_root().join("target"), PathBuf::from)
}

fn build(package: &str, features: &[&str]) {
    let mut command = std::process::Command::new("cargo");
    command
        .args(["build", "-p", package])
        .env("JREX_BUILD_ID", rt_core::BUILD_ID)
        .current_dir(repo_root());
    if !features.is_empty() {
        command.args(["--features", &features.join(",")]);
    }
    if profile() == "release" {
        command.arg("--release");
    }
    let status = command.status().expect("run cargo build");
    assert!(status.success(), "cannot build {package}");
}

fn is_fresh(artifact: &Path) -> bool {
    let Ok(modified) = std::fs::metadata(artifact).and_then(|meta| meta.modified()) else {
        return false;
    };
    newest_source(&repo_root()).is_some_and(|newest| newest <= modified)
}

fn newest_source(root: &Path) -> Option<std::time::SystemTime> {
    let mut newest = std::fs::metadata(root.join("Cargo.toml"))
        .and_then(|meta| meta.modified())
        .ok()?;
    if let Ok(lock) = std::fs::metadata(root.join("Cargo.lock")).and_then(|meta| meta.modified()) {
        newest = newest.max(lock);
    }
    let Ok(crates) = std::fs::read_dir(root.join("crates")) else {
        return Some(newest);
    };
    for entry in crates.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        if let Ok(time) = std::fs::metadata(dir.join("Cargo.toml")).and_then(|meta| meta.modified())
        {
            newest = newest.max(time);
        }
        scan(&dir.join("src"), &mut newest);
    }
    Some(newest)
}

fn scan(dir: &Path, newest: &mut std::time::SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else {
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

/// Escape `s` as a double-quoted JS string literal (PEM has only base64,
/// newlines and dashes, so this is enough).
pub(crate) fn js_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A self-signed certificate valid for both `localhost` and `127.0.0.1`.
pub(crate) fn https_identity() -> (String, String) {
    let certified =
        rcgen::generate_simple_self_signed(vec!["localhost".to_string(), "127.0.0.1".to_string()])
            .expect("generate self-signed cert");
    (certified.cert.pem(), certified.signing_key.serialize_pem())
}

/// A self-signed identity valid for exactly `name` (PEM chain + PEM key).
pub(crate) fn identity_for(name: &str) -> (String, String) {
    let c = rcgen::generate_simple_self_signed(vec![name.to_string()]).expect("generate cert");
    (c.cert.pem(), c.signing_key.serialize_pem())
}

/// GET a path and return (head, body) once the server closes (`Connection: close`).
pub(crate) fn http_get(port: u16, path: &str) -> (String, Vec<u8>) {
    let start = Instant::now();
    loop {
        if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) {
            s.set_read_timeout(Some(BOUND)).unwrap();
            s.write_all(
                format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
            )
            .unwrap();
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let split = buf
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .map(|p| p + 4)
                .unwrap_or(buf.len());
            let head = String::from_utf8_lossy(&buf[..split]).into_owned();
            return (head, buf[split..].to_vec());
        }
        if start.elapsed() > BOUND {
            panic!("client connect failed");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Run a `serve()` module whose handler is `handler_js` until it has answered
/// one GET (then keep ticking through a short flush grace), bounded by [`BOUND`],
/// while a client performs that GET. Returns (head, body).
pub(crate) fn serve_and_get(tag: &str, port: u16, handler_js: &str) -> (String, Vec<u8>) {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-engine-{tag}"));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("entry.mjs");
    let source = format!(
        r#"
import {{ serve, file, Response }} from "rt:std";

const start = Date.now();
let handledAt = 0;
const server = serve({{ host: "127.0.0.1", port: {port} }}, (req) => {{
  if (handledAt === 0) handledAt = Date.now();
  return ({handler});
}});
while (Date.now() - start < {bound_ms}) {{
  globalThis.__jsrexTick();
  if (handledAt !== 0 && Date.now() - handledAt > 250) break;
  await new Promise((r) => setTimeout(r, 5));
}}
if (handledAt === 0) throw new Error("handler never ran");
console.log("engine-{tag}: done");
"#,
        port = port,
        tag = tag,
        handler = handler_js,
        bound_ms = BOUND.as_millis(),
    );
    std::fs::write(&entry, source).unwrap();

    let client = std::thread::spawn(move || http_get(port, "/payload"));
    let mut rt = Runtime::new(&root);
    rt.run(entry.to_str().unwrap()).expect("serve module runs");
    client.join().unwrap()
}
