//! Composition test for the top-level binary.
//!
//! `rt-core` cannot depend on `rt-workers` (it sits above it), so the binary
//! composes its extension via [`rt_core::Runtime::with_extensions`]. This test
//! builds a runtime exactly that way and checks that every `op_worker_*` op is
//! registered. `rt:ui` is a module now and is covered by the loader test.
//!
//! It links V8 (the binary needs the engine), so it only builds with the same
//! feature set as `rt-cli`.

use std::path::PathBuf;

fn repo_root() -> PathBuf {
    // .../crates/rt-cli/tests/composition.rs -> repo root
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn workers_extension_composes_with_rt_core() {
    let root = repo_root();
    let dir = std::env::temp_dir().join("jsrex-cli-compose");
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("entry.mjs");

    let source = r#"
const ops = Object.keys(Deno.core.ops);
const wanted = [
  "op_worker_spawn", "op_worker_post", "op_worker_drain",
  "op_worker_terminate", "op_worker_shutdown", "op_worker_wait",
  "op_worker_post_to_parent", "op_worker_port_cell",
];
for (const name of wanted) {
  if (!ops.includes(name)) throw new Error("missing op " + name);
}

// `rt-core`, `rt-net` and friends are still registered alongside them.
if (!ops.includes("op_core_print") || !ops.includes("op_net_serve")) {
  throw new Error("rt-core's own ops are missing");
}

// A capability that became a module is absent unless it is installed.
if (ops.includes("op_ui_ssr")) throw new Error("rt:ui is still linked into core");

console.log("compose: ok");
"#;
    std::fs::write(&entry, source).unwrap();

    let extensions = vec![rt_workers::extension(rt_workers::WorkerInner::parent(
        &root,
    ))];
    let mut runtime = rt_core::Runtime::with_extensions(&root, extensions).expect("runtime builds");
    runtime
        .run(entry.to_str().unwrap())
        .expect("composition module should run cleanly");
}
