use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::abi::{Bytes, OpDesc, KIND_UNIT};
use crate::manifest::Entry;

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let mut path = std::env::temp_dir();
        path.push(format!("jsrex-loader-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

unsafe extern "C" fn noop(
    _args: *const crate::abi::Arg,
    _count: usize,
    _out: *mut crate::abi::Out,
) {
}

static OPS: [OpDesc; 1] = [OpDesc::slow(Bytes::from_slice(b"op_demo"), noop)];

static TABLE: PluginV1 = PluginV1 {
    abi: ABI_VERSION,
    build_id: Bytes::from_slice(b"dev"),
    specifier: Bytes::from_slice(b"rt:demo"),
    ops: OPS.as_ptr(),
    op_count: 1,
    init: None,
    shutdown: None,
};

#[test]
fn adopts_a_valid_table() {
    // SAFETY: `TABLE` and its pointers are statics.
    let plugin = unsafe { Plugin::from_table(&TABLE, std::ptr::null()) }.unwrap();
    assert_eq!(plugin.specifier, "rt:demo");
    assert!(plugin.op("op_demo").is_some());
    assert!(plugin.op("op_missing").is_none());
}

#[test]
fn a_missing_system_library_is_unavailable_not_broken() {
    let missing =
        "libxkbcommon-x11.so.0: cannot open shared object file: No such file or directory";
    assert!(matches!(load_error(missing), Error::Unavailable(_)));
    let broken = "librt_gpu.so: wrong ELF class: ELFCLASS32";
    assert!(matches!(load_error(broken), Error::Load(_)));
}

#[test]
fn rejects_an_abi_mismatch() {
    static BAD: PluginV1 = PluginV1 {
        abi: ABI_VERSION + 1,
        build_id: Bytes::from_slice(b"dev"),
        specifier: Bytes::from_slice(b"rt:demo"),
        ops: OPS.as_ptr(),
        op_count: 1,
        init: None,
        shutdown: None,
    };
    assert!(matches!(
        // SAFETY: `BAD` and its pointers are statics.
        unsafe { Plugin::from_table(&BAD, std::ptr::null()) },
        Err(Error::Abi { .. })
    ));
}

#[test]
fn hashes_are_stable() {
    assert_eq!(
        sha256_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn kinds_are_exported() {
    assert_eq!(KIND_UNIT, 0);
}

#[test]
fn a_missing_module_file_is_skipped_not_fatal() {
    let dir = TempDir::new("missing");
    let mut manifest = Manifest::new("dev");
    manifest.upsert(Entry::new("rt:absent", "librt_absent.so", "0"));
    manifest
        .write(&manifest_path(&dir.0))
        .expect("write manifest");
    // SAFETY: the temp directory exists and the entry points at a missing file.
    let loaded = unsafe { load_dir(&dir.0, "dev", std::ptr::null(), None) }.expect("dir load");
    assert!(loaded.plugins.is_empty());
    assert_eq!(loaded.skipped.len(), 1);
    assert!(loaded.skipped[0].contains("rt:absent"));
}

#[test]
fn a_build_mismatched_manifest_skips_every_entry() {
    let dir = TempDir::new("build");
    let mut manifest = Manifest::new("other-build");
    manifest.upsert(Entry::new("rt:absent", "librt_absent.so", "0"));
    manifest
        .write(&manifest_path(&dir.0))
        .expect("write manifest");
    // SAFETY: the temp directory exists; the build mismatch means no file is
    // ever mapped or initialised.
    let loaded = unsafe { load_dir(&dir.0, "dev", std::ptr::null(), None) }.expect("dir load");
    assert!(loaded.plugins.is_empty());
    assert_eq!(loaded.skipped.len(), 1);
    assert!(loaded.skipped[0].contains("other-build"));
}

static INIT_CALLED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" fn mark_init(_host: *const HostV1) {
    INIT_CALLED.store(true, Ordering::SeqCst);
}

#[test]
fn an_invalid_table_is_never_initialised() {
    static BAD_INIT: PluginV1 = PluginV1 {
        abi: ABI_VERSION + 1,
        build_id: Bytes::from_slice(b"dev"),
        specifier: Bytes::from_slice(b"rt:demo"),
        ops: OPS.as_ptr(),
        op_count: 1,
        init: Some(mark_init),
        shutdown: None,
    };
    INIT_CALLED.store(false, Ordering::SeqCst);
    // SAFETY: `BAD_INIT` and its pointers are statics.
    let result = unsafe { Plugin::from_table(&BAD_INIT, std::ptr::null()) };
    assert!(matches!(result, Err(Error::Abi { .. })));
    assert!(!INIT_CALLED.load(Ordering::SeqCst));
}

#[test]
fn default_names_match_the_built_crates() {
    assert_eq!(default_file_name("rt:desktop"), "librt_os.so");
    assert_eq!(default_file_name("rt:demo"), "librt_plugin_demo.so");
    assert_eq!(default_file_name("rt:auth"), "librt_auth.so");
}
