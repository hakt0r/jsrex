use std::path::PathBuf;

use crate::{Assets, ImportMap};

/// Options for constructing a runtime.
///
/// `rt-core` composes the extensions for the crates *below* it. A top-level
/// binary that also wants `rt-workers`/`rt-ui` (which sit *above* `rt-core`)
/// adds their extensions here, avoiding a dependency cycle (contracts.md §1).
#[derive(Default)]
pub struct RuntimeOptions {
    /// The project root (the directory holding `js/` and `vendor/`).
    pub root: PathBuf,
    /// Extra `deno_core` extensions, appended after the built-ins.
    pub extensions: Vec<deno_core::Extension>,
    /// PEM CA bundle the module loader trusts for `https://` imports. `None`
    /// uses the Mozilla root store (mirrors `fetch`'s `caCert` option).
    pub ca_cert: Option<String>,
    /// CDP debugger config for `--inspect`. `None` leaves the debugger off, so a
    /// plain run is unchanged.
    pub inspector: Option<InspectorOptions>,
    /// Create the V8 inspector on this runtime but bind no transport. A later
    /// `op_core_inspect_open` starts a session on the live isolate; dropping it
    /// stops the session. This is how a probe attaches without a restart.
    pub attachable: bool,
    /// An explicit import map. `None` loads `<root>/importmap.json` when present.
    pub import_map: Option<ImportMap>,
    /// Sources compiled into the binary, served instead of reading `root`.
    pub assets: Assets,
    /// The directory modules load from. `None` uses `$JSREX_MODULES`, then
    /// `modules/` next to the executable.
    pub modules: Option<PathBuf>,
}

/// Configuration for the Chrome DevTools Protocol inspector (`--inspect`).
#[derive(Clone, Debug)]
pub struct InspectorOptions {
    /// The interface the CDP server binds (e.g. `127.0.0.1`).
    pub host: String,
    /// The CDP server's TCP port (Node's default is 9229).
    pub port: u16,
    /// Pause at the entry module until a frontend attaches (`--inspect-brk`).
    pub break_on_start: bool,
}

impl InspectorOptions {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            break_on_start: false,
        }
    }

    pub fn break_on_start(mut self, break_on_start: bool) -> Self {
        self.break_on_start = break_on_start;
        self
    }
}

impl RuntimeOptions {
    /// Options rooted at `root` with no extra extensions.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            ..Default::default()
        }
    }

    /// Append an extra extension (builder form).
    pub fn extension(mut self, extension: deno_core::Extension) -> Self {
        self.extensions.push(extension);
        self
    }

    /// Trust `pem` as the CA bundle for `https://` imports (builder form).
    pub fn ca_cert(mut self, pem: impl Into<String>) -> Self {
        self.ca_cert = Some(pem.into());
        self
    }

    /// Expose a CDP inspector (builder form).
    pub fn inspector(mut self, inspector: InspectorOptions) -> Self {
        self.inspector = Some(inspector);
        self
    }

    /// Make the live isolate attachable without binding a debugger port.
    pub fn attachable(mut self, attachable: bool) -> Self {
        self.attachable = attachable;
        self
    }

    /// Use `map` instead of loading `<root>/importmap.json` (builder form).
    pub fn import_map(mut self, map: ImportMap) -> Self {
        self.import_map = Some(map);
        self
    }

    /// Serve modules from `assets` instead of `root` (builder form).
    pub fn assets(mut self, assets: Assets) -> Self {
        self.assets = assets;
        self
    }

    /// Load modules from `dir` instead of the environment default (builder form).
    pub fn modules(mut self, dir: impl Into<PathBuf>) -> Self {
        self.modules = Some(dir.into());
        self
    }
}
