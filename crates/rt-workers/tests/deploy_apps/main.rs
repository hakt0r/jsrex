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

mod deploy_client;
pub(crate) use deploy_client::*;
