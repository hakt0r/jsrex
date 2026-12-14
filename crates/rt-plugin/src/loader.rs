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
mod tests;
