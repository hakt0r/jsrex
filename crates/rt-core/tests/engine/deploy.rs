use std::sync::mpsc;
use std::time::Duration;

use rt_core::Runtime;

use super::support::{repo_root, unique_dir};

/// `serve` + `fetch` in one runtime: the loop's tick drains the reactor and a
/// client `fetch` is a waiter, not a second drainer.
#[test]
fn fetch_and_serve_share_one_runtime() {
    let root = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-fetch-serve-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("both.mjs");

    let source = r#"
import { serve, Response } from "rt:std";
const listener = serve({ host: "127.0.0.1", port: 0 }, () => new Response("local"));
const response = await fetch("http://127.0.0.1:" + listener.port + "/");
if ((await response.text()) !== "local") throw new Error("self fetch failed");
listener.close();
console.log("fetch-and-serve: ok");
"#;
    std::fs::write(&entry, source).unwrap();

    let mut rt = Runtime::new(&root);
    rt.run_auto(entry.to_str().unwrap())
        .expect("fetch and serve should coexist");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A top-level `await` on reactor work must be driven by the JS loop in
/// one-shot `run_once`, while still returning when the module settles rather
/// than keeping the open listener alive.
#[test]
fn run_once_drives_top_level_await_without_keeping_sources_alive() {
    let root = repo_root();
    let dir = unique_dir("fetch-serve-run");
    let entry = dir.join("one-shot.mjs");

    let source = r#"
import { serve, Response } from "rt:std";
const listener = serve({ host: "127.0.0.1", port: 0 }, () => new Response("local"));
const response = await fetch("http://127.0.0.1:" + listener.port + "/");
if ((await response.text()) !== "local") throw new Error("self fetch failed");
console.log("run-fetch-and-serve: ok");
"#;
    std::fs::write(&entry, source).unwrap();

    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut rt = Runtime::new(&root);
        let result = rt
            .run_once(entry.to_str().unwrap())
            .map_err(|error| error.to_string());
        let _ = sender.send(result);
    });

    let result = receiver
        .recv_timeout(Duration::from_secs(30))
        .expect("Runtime::run_once must not hang on a top-level await");
    result.expect("fetch and serve should coexist under run_once");
    let _ = std::fs::remove_dir_all(&dir);
}
