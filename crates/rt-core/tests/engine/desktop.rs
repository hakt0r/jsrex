//! `rt:desktop` wiring: the module resolves through the loader, exports its
//! four functions, and its `op_os_*` ops are registered.
//!
//! A headless machine (no display, no session bus) makes every native call
//! reject with a value; a desktop makes them resolve. Either outcome is fine —
//! what is asserted is that the surface is wired and nothing crashes.

use rt_core::{Runtime, RuntimeOptions};

use super::support::{module_dir, repo_root};

const ENTRY: &str = r#"
import { readText, writeText, open, notify, OPS } from "rt:desktop";

const api = [readText, writeText, open, notify];
if (!api.every((fn) => typeof fn === "function")) throw new Error("rt:desktop: missing export");
if (OPS.clipboardRead !== "op_os_clipboard_read" || OPS.notify !== "op_os_notify") {
  throw new Error("rt:desktop: wrong op name");
}

const settle = (promise) => promise.then(
  () => "ok",
  (error) => {
    if (!(error instanceof Error)) throw error
    return "error"
  },
);

const seen = await Promise.all([
  settle(readText()),
  settle(notify({ title: "jsrex", body: "rt:desktop wired" })),
]);
console.log("rt:desktop wired:", seen.join(","));
"#;

#[test]
fn desktop_module_is_wired() {
    let root = repo_root();
    let modules = module_dir(
        "desktop",
        &[("rt-os", "rt:desktop")],
        &["desktop", "plugin"],
    );
    let dir = std::env::temp_dir().join("jsrex-engine-desktop");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("desktop.mjs");
    std::fs::write(&entry, ENTRY).unwrap();

    let options = RuntimeOptions::new(&root).modules(&modules);
    let mut rt = Runtime::with_options(options).expect("runtime");
    rt.run(entry.to_str().unwrap())
        .expect("rt:desktop entry runs");
}
