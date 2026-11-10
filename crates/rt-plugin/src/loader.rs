//! Loading a module: hash first, then `dlopen`.
//!
//! The hash is checked **before** the library is mapped so a truncated or
//! tampered file never reaches the dynamic linker. The manifest's `build_id`
//! must equal the runtime's, so a module only ever loads on the exact build it
//! was compiled against.

use std::fmt;
use std::fs;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::abi::{HostV1, OpFn, PluginV1, ABI_VERSION, SYMBOL};
use crate::manifest::{file_name, manifest_path, Manifest};

mod error;

pub use error::Error;

/// What the manifest promises about one module file.
#[derive(Clone, Debug)]
pub struct Pin {
    pub build_id: String,
    pub sha256: String,
}

pub struct Op {
    pub name: String,
    pub func: OpFn,
    pub fast: *const (),
    pub fast_sig: u32,
    pub deferred: Option<crate::abi::AsyncOpFn>,
}

impl fmt::Debug for Op {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Op")
            .field("name", &self.name)
            .field("fast_sig", &self.fast_sig)
            .finish()
    }
}

pub struct Plugin {
    _library: Option<ManuallyDrop<libloading::Library>>,
    shutdown: Option<unsafe extern "C" fn()>,
    pub specifier: String,
    pub build_id: String,
    pub ops: Vec<Op>,
    _not_send: PhantomData<*const ()>,
}

impl fmt::Debug for Plugin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Plugin")
            .field("specifier", &self.specifier)
            .field("ops", &self.ops.len())
            .finish()
    }
}

impl Plugin {
    /// Hash, map, validate and adopt the plugin at `path`.
    ///
    /// # Safety
    /// The file must be a real jsrex module built by the same compiler and for
    /// the same runtime build. The caller owns the directory.
    pub unsafe fn open(path: &Path, pin: &Pin, host: *const HostV1) -> Result<Self, Error> {
        let actual = sha256_file(path)?;
        if !actual.eq_ignore_ascii_case(&pin.sha256) {
            return Err(Error::Hash {
                path: path.to_path_buf(),
                expected: pin.sha256.clone(),
                actual,
            });
        }
        // SAFETY: the hash was verified above, so the file is the one the
        // manifest pinned; the caller owns the directory. The handle is wrapped
        // immediately so no error path below can unload it.
        let library = match unsafe { libloading::Library::new(path) } {
            Ok(library) => ManuallyDrop::new(library),
            Err(error) => return Err(load_error(&error.to_string())),
        };
        // SAFETY: `jsrex_plugin_v1` is a static object, not a function; the
        // symbol address is the table itself.
        let table = match unsafe { library.get::<*const PluginV1>(SYMBOL) } {
            Ok(symbol) => unsafe { symbol.into_raw() }.into_raw().cast::<PluginV1>(),
            Err(_) => return Err(Error::MissingSymbol),
        };
        // SAFETY: the symbol address is the module's static table, and the
        // library is kept mapped for the process lifetime.
        let table = unsafe { &*table };
        let plugin = Self::adopt(Some(library), table)?;
        if plugin.build_id != pin.build_id {
            return Err(Error::BuildId {
                module: plugin.build_id.clone(),
                runtime: pin.build_id.clone(),
            });
        }
        // SAFETY: the module passed every check above, so it is safe to start.
        unsafe { run_init(table.init, host) };
        Ok(plugin)
    }

    /// Adopt an already-mapped table (used by tests and by an in-process module).
    ///
    /// # Safety
    /// `table` and every pointer in it must be valid for the process lifetime.
    pub unsafe fn from_table(table: &'static PluginV1, host: *const HostV1) -> Result<Self, Error> {
        let plugin = Self::adopt(None, table)?;
        // SAFETY: the table passed validation in `adopt`.
        unsafe { run_init(table.init, host) };
        Ok(plugin)
    }

    fn adopt(
        library: Option<ManuallyDrop<libloading::Library>>,
        table: &PluginV1,
    ) -> Result<Self, Error> {
        if table.abi != ABI_VERSION {
            return Err(Error::Abi {
                module: table.abi,
                runtime: ABI_VERSION,
            });
        }
        // SAFETY: the table lives as long as the mapped library.
        let specifier = unsafe { table.specifier.as_str() }.to_string();
        if !specifier.starts_with("rt:") {
            return Err(Error::Module {
                specifier,
                reason: "specifier must start with `rt:`".to_string(),
            });
        }
        // SAFETY: same table; its bytes and descriptors are process-lifetime.
        let build_id = unsafe { table.build_id.as_str() }.to_string();
        // SAFETY: `read_ops` walks only the descriptors of this table.
        let ops = unsafe { read_ops(table)? };
        Ok(Self {
            _library: library,
            shutdown: table.shutdown,
            specifier,
            build_id,
            ops,
            _not_send: PhantomData,
        })
    }

    pub fn op(&self, name: &str) -> Option<OpFn> {
        self.ops.iter().find(|op| op.name == name).map(|op| op.func)
    }

    /// Invoke the module's shutdown hook. Call only once no op can run again;
    /// the library itself is never unmapped.
    pub fn shutdown(&self) {
        if let Some(shutdown) = self.shutdown {
            // SAFETY: the library stays mapped for the process lifetime and the
            // caller guarantees no op runs after shutdown.
            unsafe { shutdown() }
        }
    }
}

unsafe fn run_init(init: Option<unsafe extern "C" fn(*const HostV1)>, host: *const HostV1) {
    if let Some(init) = init {
        // SAFETY: the host pointer is a leaked, process-lifetime static and the
        // module passed every validation.
        unsafe { init(host) }
    }
}

unsafe fn read_ops(table: &PluginV1) -> Result<Vec<Op>, Error> {
    if table.ops.is_null() && table.op_count != 0 {
        return Err(Error::Module {
            specifier: "rt:?".to_string(),
            reason: "op table is null".to_string(),
        });
    }
    let raw = if table.op_count == 0 {
        &[][..]
    } else {
        // SAFETY: a valid table promises `op_count` contiguous descriptors.
        unsafe { std::slice::from_raw_parts(table.ops, table.op_count) }
    };
    let mut ops = Vec::with_capacity(raw.len());
    for desc in raw {
        // SAFETY: a valid table promises each name is initialised bytes.
        let name = unsafe { desc.name.as_str() }.to_string();
        if name.is_empty() {
            return Err(Error::Module {
                specifier: "rt:?".to_string(),
                reason: "an op has an empty name".to_string(),
            });
        }
        if desc.func as usize == 0 {
            return Err(Error::Module {
                specifier: "rt:?".to_string(),
                reason: format!("op `{name}` has a null function"),
            });
        }
        ops.push(Op {
            name,
            func: desc.func,
            fast: desc.fast,
            fast_sig: desc.fast_sig,
            deferred: desc.deferred,
        });
    }
    Ok(ops)
}

/// The result of a directory load: the modules that started, one reason per
/// entry that was skipped for a real problem, and one per entry whose platform
/// libraries are simply absent.
pub struct Loaded {
    pub plugins: Vec<Plugin>,
    pub skipped: Vec<String>,
    pub unavailable: Vec<String>,
}

/// Load every allowed module the manifest in `dir` describes. A missing
/// manifest means a core-only runtime, not an error, and one broken entry never
/// stops the remaining modules from loading.
///
/// # Safety
/// Same contract as [`Plugin::open`] for every file in `dir`.
pub unsafe fn load_dir(
    dir: &Path,
    build_id: &str,
    host: *const HostV1,
    allow: Option<&[String]>,
) -> Result<Loaded, Error> {
    let mut loaded = Loaded {
        plugins: Vec::new(),
        skipped: Vec::new(),
        unavailable: Vec::new(),
    };
    let path = manifest_path(dir);
    if !path.exists() {
        return Ok(loaded);
    }
    let manifest = Manifest::read(&path).map_err(|error| Error::Manifest(error.to_string()))?;
    for entry in &manifest.entries {
        if !permitted(&entry.specifier, allow) {
            continue;
        }
        if manifest.build_id != build_id {
            loaded.skipped.push(format!(
                "{}: manifest is for {}, this runtime is {build_id}",
                entry.specifier, manifest.build_id
            ));
            continue;
        }
        // SAFETY: `load_dir`'s caller owns `dir` and every entry is pinned by
        // the manifest's hash and build id.
        match unsafe { load_entry(dir, entry, build_id, host) } {
            Ok(plugin) => loaded.plugins.push(plugin),
            Err(Error::Unavailable(reason)) => {
                loaded
                    .unavailable
                    .push(format!("{}: {reason}", entry.specifier));
            }
            Err(error) => loaded.skipped.push(format!("{}: {error}", entry.specifier)),
        }
    }
    Ok(loaded)
}

unsafe fn load_entry(
    dir: &Path,
    entry: &crate::manifest::Entry,
    build_id: &str,
    host: *const HostV1,
) -> Result<Plugin, Error> {
    let file = dir.join(file_name(&entry.path));
    let pin = Pin {
        build_id: build_id.to_string(),
        sha256: entry.sha256.clone(),
    };
    // SAFETY: the caller owns `dir` and the pin comes from the manifest.
    let plugin = unsafe { Plugin::open(&file, &pin, host)? };
    if plugin.specifier != entry.specifier {
        return Err(Error::Module {
            specifier: entry.specifier.clone(),
            reason: format!("file declares `{}`", plugin.specifier),
        });
    }
    Ok(plugin)
}

/// `dlopen` reports a missing dependency as `<lib>: cannot open shared object
/// file`. The module file itself was hashed just above, so that message can only
/// describe a system library the host does not have — not a broken module.
fn load_error(reason: &str) -> Error {
    if reason.contains("cannot open shared object file") {
        Error::Unavailable(reason.to_string())
    } else {
        Error::Load(reason.to_string())
    }
}

fn permitted(specifier: &str, allow: Option<&[String]>) -> bool {
    allow.map_or(true, |allow| {
        allow.iter().any(|allowed| {
            specifier == allowed
                || specifier
                    .strip_prefix(allowed)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    })
}

#[cfg(target_os = "windows")]
const AFFIXES: (&str, &str) = ("", ".dll");
#[cfg(target_os = "macos")]
const AFFIXES: (&str, &str) = ("lib", ".dylib");
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const AFFIXES: (&str, &str) = ("lib", ".so");

/// The conventional file name for an `rt:` module on this platform.
pub fn default_file_name(spec: &str) -> String {
    let (prefix, suffix) = AFFIXES;
    format!("{prefix}{}{suffix}", module_stem(spec))
}

fn module_stem(spec: &str) -> String {
    match spec {
        "rt:desktop" => "rt_os".to_string(),
        "rt:demo" => "rt_plugin_demo".to_string(),
        _ => spec.replace(':', "_"),
    }
}

pub fn sha256_file(path: &Path) -> Result<String, Error> {
    let bytes = fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        source: error,
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hex(&hasher.finalize()))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex(&hasher.finalize())
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(test)]
mod tests {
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
}
