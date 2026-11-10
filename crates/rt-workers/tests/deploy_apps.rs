//! End-to-end `jsrex deploy`: a real `JSRX1` bundle over TCP, a worker isolate
//! serving it, and a hot swap to a second version. Needs the full runtime plus
//! the `rt-workers` extension, so it lives here rather than in `rt-core`.
#![cfg(feature = "engine-core")]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rt_core::Runtime;

/// Failure bound for the in-process deploy node. A healthy run is seconds; this
/// only catches a stall in the node runtime itself (the client's own HTTP steps
/// are bounded below).
const NODE_BOUND: Duration = Duration::from_secs(180);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn runtime(root: &Path) -> Runtime {
    stage_modules();
    let extension = rt_workers::engine::extension(rt_workers::engine::WorkerInner::parent(root));
    Runtime::with_extensions(root, vec![extension]).expect("build a runtime with rt:workers")
}

/// The deploy path signs tokens and derives keys, which is `rt:web` work now.
/// Stage the modules once per test process and let every runtime in it see them.
fn stage_modules() {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let out = std::env::temp_dir().join("jsrex-worker-modules".to_string());
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).expect("module dir");
        let mut manifest = rt_plugin::manifest::Manifest::new(rt_core::BUILD_ID);
        for package in ["rt-web", "rt-ffi", "rt-tokenize"] {
            let entry = stage_one(&out, package);
            manifest.upsert(entry);
        }
        manifest
            .write(&rt_plugin::manifest::manifest_path(&out))
            .expect("manifest");
        out
    });
    std::env::set_var("JSREX_MODULES", dir);
}

fn stage_one(dir: &Path, package: &str) -> rt_plugin::manifest::Entry {
    let file = format!("lib{}.so", package.replace('-', "_"));
    let source = target_dir().join(profile()).join(&file);
    if !is_fresh(&source) {
        let status = std::process::Command::new("cargo")
            .args(["build", "-p", package])
            .env("JREX_BUILD_ID", rt_core::BUILD_ID)
            .current_dir(repo_root())
            .status()
            .expect("run cargo build");
        assert!(status.success(), "cannot build {package}");
    }
    let target = dir.join(&file);
    std::fs::copy(&source, &target).expect("copy module");
    let sha256 = rt_plugin::loader::sha256_file(&target).expect("hash module");
    rt_plugin::manifest::Entry::new(specifier(package), file, sha256)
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

fn specifier(package: &str) -> &'static str {
    match package {
        "rt-web" => "rt:web",
        "rt-ffi" => "rt:ffi",
        _ => "rt:tokenize",
    }
}

#[test]
fn deploy_pushes_hot_swaps_and_lists() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-deploy-apps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("node.mjs");

    let source = r#"
import { deployServe, generateDeployKey, packBundle, Response, signDeployToken } from "rt:std";
import { writeFile, readFile, fileSignal } from "rt:io";
import { effect } from "rt:signals";

const root = globalThis.__deployRoot;
const { privateJwk, publicJwk } = await generateDeployKey();
const token = await signDeployToken({ privateJwk, scope: ["127.0.0.1"], ttl: 600 });
const wrongScope = await signDeployToken({ privateJwk, scope: ["other.example"], ttl: 600 });
const node = await deployServe({
  root,
  memory: true,
  name: "deploy-test",
  keys: [publicJwk],
  host: "127.0.0.1",
  port: 0,
  routes: (router) => router.get("/health", () => Response.json({ ok: true })),
});
const server = node.server;

const encoder = new TextEncoder();
const pack = (code) =>
  packBundle({
    host: "127.0.0.1",
    entry: "index.js",
    files: [
      { path: "index.js", bytes: encoder.encode(code) },
      { path: "assets/a.txt", bytes: encoder.encode("a") },
    ],
  });
const bundle = async (text) => pack("export const fetch = () => new Response(" + JSON.stringify(text) + ")");
const mappedBundle = (target) =>
  packBundle({
    host: "127.0.0.1",
    entry: "index.js",
    files: [
      {
        path: "index.js",
        bytes: encoder.encode("import { greet } from 'greet'\nexport const fetch = () => new Response(greet)"),
      },
      { path: "vendor/greet.js", bytes: encoder.encode("export const greet = 'mapped'") },
      {
        path: "importmap.json",
        bytes: encoder.encode(JSON.stringify({ imports: { greet: target } })),
      },
    ],
  });
const brokenImportBundle = () =>
  packBundle({
    host: "127.0.0.1",
    entry: "index.js",
    files: [
      {
        path: "index.js",
        bytes: encoder.encode("import { greet } from 'greet'\nexport const fetch = () => new Response(greet)"),
      },
      { path: "vendor/greet.js", bytes: encoder.encode("import 'nope'\nexport const greet = 'mapped'") },
      {
        path: "importmap.json",
        bytes: encoder.encode(JSON.stringify({ imports: { greet: './vendor/greet.js' } })),
      },
    ],
  });
const staticBundle = () =>
  packBundle({
    host: "127.0.0.1",
    entry: "index.html",
    files: [{ path: "index.html", bytes: encoder.encode("<h1>static</h1>") }],
  });
await writeFile(`${root}/v1.bin`, await bundle("v1"));
await writeFile(`${root}/v2.bin`, await bundle("v2"));
await writeFile(`${root}/mapped.bin`, await mappedBundle("./vendor/greet.js"));
await writeFile(`${root}/broken-map.bin`, await mappedBundle("./vendor/missing.js"));
await writeFile(`${root}/broken-import.bin`, await brokenImportBundle());
await writeFile(`${root}/bad.bin`, await pack("export const fetch = ("));
await writeFile(`${root}/static.bin`, await staticBundle());
await writeFile(`${root}/token`, token);
await writeFile(`${root}/wrong`, wrongScope);
await writeFile(`${root}/port`, String(server.port));

const done = fileSignal(`${root}/done`);
const finished = new Promise((resolve) => {
  let dispose;
  dispose = effect(() => {
    const value = done.value;
    if (value instanceof Uint8Array && value.length > 0) {
      dispose?.();
      resolve();
    }
  });
});
await finished;
done.dispose();
const result = await readFile(`${root}/done`, { encoding: "utf8" });
if (result !== "ok") throw new Error("client reported: " + result);
await node.close();
console.log("deploy: ok");
"#;
    std::fs::write(&entry, source).unwrap();

    let client_dir = dir.clone();
    let client = std::thread::spawn(move || deploy_client(&client_dir));

    let wrapper = dir.join("run.mjs");
    let bootstrap = format!(
        "globalThis.__deployRoot = {};\nawait import('./node.mjs');\n",
        json_string(&dir)
    );
    std::fs::write(&wrapper, bootstrap).unwrap();

    run_node(&dir, &root, &wrapper);

    let result = client.join().unwrap();
    assert_eq!(result, "ok", "deploy client failed");
    let _ = std::fs::remove_dir_all(&dir);
}

fn run_node(dir: &Path, root: &Path, entry: &Path) {
    let (sender, receiver) = mpsc::channel();
    let root = root.to_path_buf();
    let entry = entry.to_path_buf();
    std::thread::spawn(move || {
        let mut rt = runtime(&root);
        let result = rt
            .run_auto(entry.to_str().expect("utf-8 entry"))
            .map_err(|error| error.to_string());
        let _ = sender.send(result);
    });
    match receiver.recv_timeout(NODE_BOUND) {
        Ok(Ok(())) => {}
        Ok(Err(error)) => panic!("deploy node: {error}"),
        Err(_) => {
            let phase = std::fs::read_to_string(dir.join("phase"))
                .unwrap_or_else(|_| String::from("<none>"));
            let done = std::fs::read_to_string(dir.join("done"))
                .unwrap_or_else(|_| String::from("<no done marker>"));
            panic!(
                "deploy node stalled for {NODE_BOUND:?}; last client phase {phase:?}, client done marker {done:?}"
            );
        }
    }
}

fn phase(dir: &Path, name: &str) {
    let _ = std::fs::write(dir.join("phase"), name);
}

fn json_string(value: &Path) -> String {
    let text = value.display().to_string();
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn deploy_client(dir: &Path) -> String {
    let Ok(port) = wait_for(dir.join("port")).map(|text| text.trim().to_string()) else {
        return write_done(dir, "no port");
    };
    let Ok(port) = port.parse::<u16>() else {
        return write_done(dir, "bad port");
    };
    let (Ok(v1), Ok(v2), Ok(bad), Ok(static_bundle), Ok(mapped), Ok(broken_map), Ok(broken_import)) = (
        std::fs::read(dir.join("v1.bin")),
        std::fs::read(dir.join("v2.bin")),
        std::fs::read(dir.join("bad.bin")),
        std::fs::read(dir.join("static.bin")),
        std::fs::read(dir.join("mapped.bin")),
        std::fs::read(dir.join("broken-map.bin")),
        std::fs::read(dir.join("broken-import.bin")),
    ) else {
        return write_done(dir, "no bundle");
    };
    let (Ok(token), Ok(wrong)) = (
        std::fs::read_to_string(dir.join("token")),
        std::fs::read_to_string(dir.join("wrong")),
    ) else {
        return write_done(dir, "no token");
    };

    phase(dir, "health");
    let health = get(port, "/health");
    if !health.starts_with("HTTP/1.1 200") || !health.contains("\"ok\":true") {
        return write_done(dir, &format!("health route missing: {health}"));
    }

    phase(dir, "upload v1");
    let first = post(port, &v1, &token);
    if !first.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("v1 upload: {first}"));
    }
    phase(dir, "serve v1");
    let served = get(port, "/");
    if !served.ends_with("v1") {
        return write_done(dir, &format!("v1 not served: {served}"));
    }
    phase(dir, "reject broken entry");
    let broken = post(port, &bad, &token);
    if broken.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("broken entry accepted: {broken}"));
    }
    if !broken.starts_with("HTTP/1.1 502") {
        return write_done(dir, &format!("broken entry status: {broken}"));
    }
    let stranded = get(port, "/");
    if !stranded.ends_with("v1") {
        return write_done(dir, &format!("broken entry flipped route: {stranded}"));
    }
    let denied_scope = post(port, &v2, &wrong);
    if !denied_scope.starts_with("HTTP/1.1 403") {
        return write_done(dir, &format!("wrong scope accepted: {denied_scope}"));
    }
    let scoped = get(port, "/");
    if !scoped.ends_with("v1") {
        return write_done(dir, &format!("wrong scope flipped route: {scoped}"));
    }
    phase(dir, "upload v2");
    let second = post(port, &v2, &token);
    if !second.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("v2 upload: {second}"));
    }
    phase(dir, "hot swap");
    let swapped = get(port, "/");
    if !swapped.ends_with("v2") {
        return write_done(dir, &format!("hot swap failed: {swapped}"));
    }
    phase(dir, "upload mapped bundle");
    let mapped_deploy = post(port, &mapped, &token);
    if !mapped_deploy.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("mapped upload: {mapped_deploy}"));
    }
    phase(dir, "serve mapped");
    let mapped_served = get(port, "/");
    if !mapped_served.ends_with("mapped") {
        return write_done(dir, &format!("import map not applied: {mapped_served}"));
    }
    phase(dir, "dangling import map");
    let dangling = post(port, &broken_map, &token);
    if !dangling.starts_with("HTTP/1.1 400") {
        return write_done(dir, &format!("dangling map status: {dangling}"));
    }
    phase(dir, "broken import");
    let broken_import = post(port, &broken_import, &token);
    if broken_import.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("broken import accepted: {broken_import}"));
    }
    let still_mapped = get(port, "/");
    if !still_mapped.ends_with("mapped") {
        return write_done(dir, &format!("bad bundle flipped route: {still_mapped}"));
    }
    phase(dir, "static bundle");
    let static_deploy = post(port, &static_bundle, &token);
    if !static_deploy.starts_with("HTTP/1.1 201") {
        return write_done(dir, &format!("static upload: {static_deploy}"));
    }
    let static_served = get(port, "/");
    if !static_served.contains("<h1>static</h1>") {
        return write_done(dir, &format!("static not served: {static_served}"));
    }
    let denied = get(port, "/_deploy");
    if !denied.starts_with("HTTP/1.1 401") {
        return write_done(dir, &format!("missing token accepted: {denied}"));
    }
    write_done(dir, "ok")
}

fn write_done(dir: &Path, text: &str) -> String {
    let _ = std::fs::write(dir.join("done"), text);
    text.to_string()
}

fn wait_for(path: PathBuf) -> Result<String, std::io::Error> {
    let deadline = Instant::now() + NODE_BOUND;
    loop {
        match std::fs::read_to_string(&path) {
            Ok(text) if !text.is_empty() => return Ok(text),
            _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "wait_for",
                ))
            }
        }
    }
}

fn post(port: u16, body: &[u8], token: &str) -> String {
    let head = format!(
        "POST /_deploy HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/x-jsrex-bundle\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    exchange(port, head.as_bytes(), body)
}

fn get(port: u16, path: &str) -> String {
    let head = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    exchange(port, head.as_bytes(), b"")
}

fn exchange(port: u16, head: &[u8], body: &[u8]) -> String {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return "connect failed".to_string();
    };
    stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
    if stream.write_all(head).is_err() || stream.write_all(body).is_err() {
        return "write failed".to_string();
    }
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response);
    String::from_utf8_lossy(&response).into_owned()
}
