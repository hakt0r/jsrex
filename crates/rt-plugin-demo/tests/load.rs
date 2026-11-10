//! Proof that the real `rt:` module loads and executes from its built `.so`.
//!
//! The library is a `cdylib` and must stay engine-free: it may never link `v8`
//! or `deno_core`, because exactly one runtime owns V8. This test is the
//! executable proof — it `dlopen`s the artifact and calls its ops.

use std::path::{Path, PathBuf};
use std::process::Command;

use rt_plugin::abi::{Arg, Bytes, Out, KIND_STR, KIND_U32, KIND_UNIT};
use rt_plugin::loader::{sha256_file, Pin, Plugin};

const LIBRARY: &str = "librt_plugin_demo.so";

#[test]
fn the_real_module_loads_and_runs() {
    let path = library_path();
    let build_id = std::env::var("JREX_BUILD_ID").unwrap_or_else(|_| "dev".to_string());
    let pin = Pin {
        build_id,
        sha256: sha256_file(&path).expect("hash the module"),
    };
    let plugin = unsafe { Plugin::open(&path, &pin, std::ptr::null()) }.expect("open the module");

    assert_eq!(plugin.specifier, "rt:demo");
    assert!(plugin.op("op_demo_add").is_some());
    assert!(plugin.op("op_demo_json").is_some());

    let sum = call(&plugin, "op_demo_add", &[u32_arg(20), u32_arg(22)]);
    assert_eq!(sum.kind, KIND_U32);
    assert_eq!(sum.num, 42.0);

    let greeting = call(&plugin, "op_demo_greeting", &[str_arg("world")]);
    assert_eq!(greeting.kind, KIND_STR);
    assert_eq!(unsafe { greeting.bytes.as_str() }, "hello, world");

    let tampered = Pin {
        build_id: pin.build_id.clone(),
        sha256: "00".repeat(32),
    };
    assert!(unsafe { Plugin::open(&path, &tampered, std::ptr::null()) }.is_err());
}

fn call(plugin: &Plugin, name: &str, args: &[Arg]) -> Out {
    let func = plugin.op(name).expect("the module declares the op");
    let mut out = Out {
        kind: KIND_UNIT,
        num: 0.0,
        wide: 0,
        bytes: Bytes::EMPTY,
    };
    unsafe { func(args.as_ptr(), args.len(), &mut out) };
    out
}

fn u32_arg(value: u32) -> Arg {
    Arg {
        kind: KIND_U32,
        num: value as f64,
        wide: 0,
        bytes: Bytes::EMPTY,
    }
}

fn str_arg(value: &'static str) -> Arg {
    Arg {
        kind: KIND_STR,
        num: 0.0,
        wide: 0,
        bytes: Bytes::from_slice(value.as_bytes()),
    }
}

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().expect("the test binary path");
    let dir = exe.parent().unwrap_or(Path::new("."));
    if let Some(found) = search(dir) {
        return found;
    }
    build_workspace();
    search(dir).expect("the module is built")
}

fn search(start: &Path) -> Option<PathBuf> {
    start.ancestors().find_map(candidate)
}

fn candidate(dir: &Path) -> Option<PathBuf> {
    let direct = dir.join(LIBRARY);
    if direct.is_file() {
        return Some(direct);
    }
    let nested = dir.join("deps").join(LIBRARY);
    nested.is_file().then_some(nested)
}

fn build_workspace() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut command = Command::new(cargo);
    command
        .args(["build", "-p", "rt-plugin-demo"])
        .current_dir(workspace_root());
    if !cfg!(debug_assertions) {
        command.arg("--release");
    }
    let status = command.status().expect("run cargo build");
    assert!(status.success(), "cargo build -p rt-plugin-demo failed");
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|dir| is_workspace(dir))
        .expect("the workspace root")
        .to_path_buf()
}

fn is_workspace(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("Cargo.toml"))
        .map(|text| text.contains("[workspace]"))
        .unwrap_or(false)
}
