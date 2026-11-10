//! Track A — engine embedding.
//!
//! `deno_core` is embedded through an exact pin; the embedding layer stays thin
//! so we can drop to the raw `v8` crate if `deno_core`'s future becomes unclear.
//! All built-in JS is plain JS (no TS), which keeps the zero-TypeScript rule
//! honest.
//!
//! The engine itself lives behind the `engine` cargo feature, which is **off by
//! default** (`deno_core` and its transitive V8 take a very long time to build).
//! With the feature off the crate still compiles and tests: [`Runtime`] is a
//! lightweight stub, but the parts that do not need V8 — [`module_path`],
//! [`resolve_specifier`], [`ImportMap`] and [`poll_drain`] — are the real ones
//! used by the engine path.
//!
//! With `--features engine` the crate constructs a [`deno_core::JsRuntime`],
//! registers the `op_sig_*`/`op_ring_*`/`op_core_*` ops, installs an ESM loader
//! for the `rt:` scheme (URL imports + a minimal import map) and exposes
//! [`Runtime::run`].

// Only the stub runtime (no `engine`) names these at the crate root; the
// engine build imports its own in `engine.rs`.
#[cfg(not(feature = "engine-core"))]
use std::path::{Path, PathBuf};

mod assets;
mod bundle;
mod graph;
mod import_map;
pub mod loader;
pub mod trace;

#[cfg(feature = "engine-core")]
mod engine;

pub use assets::{Assets, EMBEDDED_ROOT};
pub use bundle::Bundle;
pub use import_map::{ImportMap, ImportMapError, IMPORT_MAP_FILE};
pub use loader::{path_to_file_url, resolve_specifier, ResolveError};

pub use rt_http as http;
pub use rt_net as net;
pub use rt_ring as ring;
pub use rt_signals as signals;

/// The engine crate we embed.
pub const ENGINE_CRATE: &str = "deno_core";

/// The runtime build a downloadable module must match. A release exports
/// `JREX_BUILD_ID` (the git short SHA) so the binary and every module agree; a
/// dev build without it is `dev`.
pub const BUILD_ID: &str = env!("JREX_BUILD_ID");

/// The bundle file that lists the `rt:` modules a compiled program may load.
/// It is absent for an uncompiled runtime, which loads every installed module.
pub const MODULE_ALLOWLIST: &str = "__jsrex_modules__";
/// Exact engine pin (see `contracts.md` §5).
pub const ENGINE_PIN: &str = "=0.412.0";
/// The resolved V8 version, from `deno_core`'s transitive `deno_v8` — **not** a
/// direct dependency. `rt-core` deliberately does not pin `v8` itself: a second
/// copy would only double the build time and binary size. `deno_core =0.412.0`
/// reaches `v8 =150.4.0` through `deno_v8 =0.4.0` (verify with
/// `cargo tree -p rt-core --features engine -i v8`).
pub const V8_PIN: &str = "=150.4.0";

/// Map an `rt:` specifier to its source file, per `contracts.md` §3.
///
/// The returned path is relative to the project root (the directory that
/// contains `js/` and `vendor/`).
pub fn module_path(specifier: &str) -> Option<&'static str> {
    match specifier {
        "rt:signals" => Some("js/rt/signals.js"),
        "rt:bus" => Some("js/rt/bus.js"),
        "rt:pubsub" => Some("js/rt/pubsub.js"),
        "rt:cells" => Some("js/rt/cells.js"),
        "rt:cloud" => Some("js/rt/cloud.js"),
        "rt:apps" => Some("js/rt/apps.js"),
        "rt:deploy" => Some("js/rt/deploy.js"),
        "rt:gateway" => Some("js/rt/gateway.js"),
        "rt:dns" => Some("js/rt/dns.js"),
        "rt:std" => Some("js/rt/std.js"),
        "rt:net" => Some("js/rt/net.js"),
        "rt:global" => Some("js/rt/global.js"),
        "rt:serve" => Some("js/rt/serve.js"),
        "rt:http" => Some("js/rt/http.js"),
        "rt:quic" => Some("js/rt/quic.js"),
        "rt:io" => Some("js/rt/io.js"),
        "rt:secrets" => Some("js/rt/secrets.js"),
        "rt:auth" => Some("js/rt/auth.js"),
        "rt:systemd" => Some("js/rt/systemd.js"),
        "rt:os" => Some("js/rt/os.js"),
        "rt:desktop" => Some("js/rt/desktop.js"),
        "rt:x11" => Some("js/rt/x11.js"),
        "rt:x11/wire.js" => Some("js/rt/x11/wire.js"),
        "rt:x11/server" => Some("js/rt/x11/server.js"),
        "rt:x11/server/connection.js" => Some("js/rt/x11/server/connection.js"),
        "rt:x11/server/dispatch.js" => Some("js/rt/x11/server/dispatch.js"),
        "rt:x11/server/access.js" => Some("js/rt/x11/server/access.js"),
        "rt:x11/server/bitmap.js" => Some("js/rt/x11/server/bitmap.js"),
        "rt:x11/server/color-names.js" => Some("js/rt/x11/server/color-names.js"),
        "rt:x11/server/ctx.js" => Some("js/rt/x11/server/ctx.js"),
        "rt:x11/server/damage.js" => Some("js/rt/x11/server/damage.js"),
        "rt:x11/server/events.js" => Some("js/rt/x11/server/events.js"),
        "rt:x11/server/extensions.js" => Some("js/rt/x11/server/extensions.js"),
        "rt:x11/server/grabs.js" => Some("js/rt/x11/server/grabs.js"),
        "rt:x11/server/keymap.js" => Some("js/rt/x11/server/keymap.js"),
        "rt:x11/server/pictures.js" => Some("js/rt/x11/server/pictures.js"),
        "rt:x11/server/properties.js" => Some("js/rt/x11/server/properties.js"),
        "rt:x11/server/regions.js" => Some("js/rt/x11/server/regions.js"),
        "rt:x11/server/resources.js" => Some("js/rt/x11/server/resources.js"),
        "rt:x11/server/selections.js" => Some("js/rt/x11/server/selections.js"),
        "rt:x11/server/state.js" => Some("js/rt/x11/server/state.js"),
        "rt:x11/server/view.js" => Some("js/rt/x11/server/view.js"),
        "rt:x11/server/windows.js" => Some("js/rt/x11/server/windows.js"),
        "rt:x11/server/core/atoms.js" => Some("js/rt/x11/server/core/atoms.js"),
        "rt:x11/server/core/colormap.js" => Some("js/rt/x11/server/core/colormap.js"),
        "rt:x11/server/core/cursor.js" => Some("js/rt/x11/server/core/cursor.js"),
        "rt:x11/server/core/draw.js" => Some("js/rt/x11/server/core/draw.js"),
        "rt:x11/server/core/draw_paths.js" => Some("js/rt/x11/server/core/draw_paths.js"),
        "rt:x11/server/core/draw_text.js" => Some("js/rt/x11/server/core/draw_text.js"),
        "rt:x11/server/core/fonts.js" => Some("js/rt/x11/server/core/fonts.js"),
        "rt:x11/server/core/gc.js" => Some("js/rt/x11/server/core/gc.js"),
        "rt:x11/server/core/helpers.js" => Some("js/rt/x11/server/core/helpers.js"),
        "rt:x11/server/core/hosts.js" => Some("js/rt/x11/server/core/hosts.js"),
        "rt:x11/server/core/index.js" => Some("js/rt/x11/server/core/index.js"),
        "rt:x11/server/core/input.js" => Some("js/rt/x11/server/core/input.js"),
        "rt:x11/server/core/keyboard.js" => Some("js/rt/x11/server/core/keyboard.js"),
        "rt:x11/server/core/misc.js" => Some("js/rt/x11/server/core/misc.js"),
        "rt:x11/server/core/selection.js" => Some("js/rt/x11/server/core/selection.js"),
        "rt:x11/server/core/windows.js" => Some("js/rt/x11/server/core/windows.js"),
        "rt:x11/server/protocol/atoms.js" => Some("js/rt/x11/server/protocol/atoms.js"),
        "rt:x11/server/protocol/composite.js" => Some("js/rt/x11/server/protocol/composite.js"),
        "rt:x11/server/protocol/damage.js" => Some("js/rt/x11/server/protocol/damage.js"),
        "rt:x11/server/protocol/dri3.js" => Some("js/rt/x11/server/protocol/dri3.js"),
        "rt:x11/server/protocol/errors.js" => Some("js/rt/x11/server/protocol/errors.js"),
        "rt:x11/server/protocol/events.js" => Some("js/rt/x11/server/protocol/events.js"),
        "rt:x11/server/protocol/extensions.js" => Some("js/rt/x11/server/protocol/extensions.js"),
        "rt:x11/server/protocol/glx.js" => Some("js/rt/x11/server/protocol/glx.js"),
        "rt:x11/server/protocol/mitshm.js" => Some("js/rt/x11/server/protocol/mitshm.js"),
        "rt:x11/server/protocol/opcodes.js" => Some("js/rt/x11/server/protocol/opcodes.js"),
        "rt:x11/server/protocol/present.js" => Some("js/rt/x11/server/protocol/present.js"),
        "rt:x11/server/protocol/randr.js" => Some("js/rt/x11/server/protocol/randr.js"),
        "rt:x11/server/protocol/reader.js" => Some("js/rt/x11/server/protocol/reader.js"),
        "rt:x11/server/protocol/render.js" => Some("js/rt/x11/server/protocol/render.js"),
        "rt:x11/server/protocol/replies.js" => Some("js/rt/x11/server/protocol/replies.js"),
        "rt:x11/server/protocol/schema.js" => Some("js/rt/x11/server/protocol/schema.js"),
        "rt:x11/server/protocol/setup.js" => Some("js/rt/x11/server/protocol/setup.js"),
        "rt:x11/server/protocol/shape.js" => Some("js/rt/x11/server/protocol/shape.js"),
        "rt:x11/server/protocol/sync.js" => Some("js/rt/x11/server/protocol/sync.js"),
        "rt:x11/server/protocol/writer.js" => Some("js/rt/x11/server/protocol/writer.js"),
        "rt:x11/server/protocol/xauth.js" => Some("js/rt/x11/server/protocol/xauth.js"),
        "rt:x11/server/protocol/xcmisc.js" => Some("js/rt/x11/server/protocol/xcmisc.js"),
        "rt:x11/server/protocol/xfixes.js" => Some("js/rt/x11/server/protocol/xfixes.js"),
        "rt:x11/server/protocol/xinerama.js" => Some("js/rt/x11/server/protocol/xinerama.js"),
        "rt:x11/server/protocol/xinput.js" => Some("js/rt/x11/server/protocol/xinput.js"),
        "rt:x11/server/protocol/xkb.js" => Some("js/rt/x11/server/protocol/xkb.js"),
        "rt:x11/server/protocol/xres.js" => Some("js/rt/x11/server/protocol/xres.js"),
        "rt:x11/server/protocol/xtest.js" => Some("js/rt/x11/server/protocol/xtest.js"),
        "rt:x11/server/ext/bigreq.js" => Some("js/rt/x11/server/ext/bigreq.js"),
        "rt:x11/server/ext/composite.js" => Some("js/rt/x11/server/ext/composite.js"),
        "rt:x11/server/ext/damage.js" => Some("js/rt/x11/server/ext/damage.js"),
        "rt:x11/server/ext/dri3.js" => Some("js/rt/x11/server/ext/dri3.js"),
        "rt:x11/server/ext/glx-config.js" => Some("js/rt/x11/server/ext/glx-config.js"),
        "rt:x11/server/ext/glx.js" => Some("js/rt/x11/server/ext/glx.js"),
        "rt:x11/server/ext/index.js" => Some("js/rt/x11/server/ext/index.js"),
        "rt:x11/server/ext/mitshm.js" => Some("js/rt/x11/server/ext/mitshm.js"),
        "rt:x11/server/ext/pin.js" => Some("js/rt/x11/server/ext/pin.js"),
        "rt:x11/server/ext/present.js" => Some("js/rt/x11/server/ext/present.js"),
        "rt:x11/server/ext/randr-outputs.js" => Some("js/rt/x11/server/ext/randr-outputs.js"),
        "rt:x11/server/ext/randr.js" => Some("js/rt/x11/server/ext/randr.js"),
        "rt:x11/server/ext/render-glyphs.js" => Some("js/rt/x11/server/ext/render-glyphs.js"),
        "rt:x11/server/ext/render-gradient.js" => Some("js/rt/x11/server/ext/render-gradient.js"),
        "rt:x11/server/ext/render-image.js" => Some("js/rt/x11/server/ext/render-image.js"),
        "rt:x11/server/ext/render-paint.js" => Some("js/rt/x11/server/ext/render-paint.js"),
        "rt:x11/server/ext/render-requests.js" => Some("js/rt/x11/server/ext/render-requests.js"),
        "rt:x11/server/ext/render-shapes.js" => Some("js/rt/x11/server/ext/render-shapes.js"),
        "rt:x11/server/ext/render.js" => Some("js/rt/x11/server/ext/render.js"),
        "rt:x11/server/ext/shape.js" => Some("js/rt/x11/server/ext/shape.js"),
        "rt:x11/server/ext/sync-events.js" => Some("js/rt/x11/server/ext/sync-events.js"),
        "rt:x11/server/ext/sync-fence.js" => Some("js/rt/x11/server/ext/sync-fence.js"),
        "rt:x11/server/ext/sync-model.js" => Some("js/rt/x11/server/ext/sync-model.js"),
        "rt:x11/server/ext/sync.js" => Some("js/rt/x11/server/ext/sync.js"),
        "rt:x11/server/ext/xcmisc.js" => Some("js/rt/x11/server/ext/xcmisc.js"),
        "rt:x11/server/ext/xfixes.js" => Some("js/rt/x11/server/ext/xfixes.js"),
        "rt:x11/server/ext/xinerama.js" => Some("js/rt/x11/server/ext/xinerama.js"),
        "rt:x11/server/ext/xinput-events.js" => Some("js/rt/x11/server/ext/xinput-events.js"),
        "rt:x11/server/ext/xinput-properties.js" => {
            Some("js/rt/x11/server/ext/xinput-properties.js")
        }
        "rt:x11/server/ext/xinput-wire.js" => Some("js/rt/x11/server/ext/xinput-wire.js"),
        "rt:x11/server/ext/xinput.js" => Some("js/rt/x11/server/ext/xinput.js"),
        "rt:x11/server/ext/xkb-mutators.js" => Some("js/rt/x11/server/ext/xkb-mutators.js"),
        "rt:x11/server/ext/xkb-wire.js" => Some("js/rt/x11/server/ext/xkb-wire.js"),
        "rt:x11/server/ext/xkb.js" => Some("js/rt/x11/server/ext/xkb.js"),
        "rt:x11/server/ext/xres.js" => Some("js/rt/x11/server/ext/xres.js"),
        "rt:x11/server/ext/xtest.js" => Some("js/rt/x11/server/ext/xtest.js"),
        "rt:process" => Some("js/rt/process.js"),
        "rt:stun" => Some("js/rt/stun.js"),
        "rt:turn" => Some("js/rt/turn.js"),
        "rt:async" => Some("js/rt/async.js"),
        "rt:workers" => Some("js/rt/workers.js"),
        "rt:ffi" => Some("js/rt/ffi.js"),
        "rt:compile" => Some("js/rt/compile.js"),
        "rt:dev" => Some("js/rt/dev.js"),
        "rt:service" => Some("js/rt/service.js"),
        "rt:acme" => Some("js/rt/acme.js"),
        "rt:ui" => Some("js/rt/ui.js"),
        "rt:ui/gpui" => Some("js/rt/ui/gpui.js"),
        "rt:ui/webview" => Some("js/rt/ui/webview_window.js"),
        "rt:gpui" => Some("js/rt/gpui.js"),
        "rt:ui/jsx-runtime" => Some("js/rt/ui/jsx-runtime.js"),
        "rt:jsx" => Some("js/rt/jsx.js"),
        "rt:mcp" => Some("js/rt/mcp.js"),
        "rt:repl" => Some("js/rt/repl.js"),
        "test:runner" => Some("js/rt/test/runner.js"),
        _ => None,
    }
}

/// The once-per-tick drain: take the whole pending batch in one call, leaving
/// the buffer empty.
///
/// This models the batch-per-drain protocol (`contracts.md` §4): a source fills
/// the buffer asynchronously, and a single `op_sig_drain` per loop tick drains it
/// so JS can apply it inside one `batch()`. A second call in the same tick
/// yields nothing. Available in both build modes.
pub fn poll_drain(signals: &mut rt_signals::Signals) -> Vec<rt_signals::Update> {
    signals.drain()
}

/// An error from constructing or running a [`Runtime`].
#[derive(Debug)]
pub enum Error {
    /// `Runtime::run` was called in a build without the `engine` feature.
    EngineDisabled,
    /// `rt:`/URL specifier resolution failed.
    Resolve(ResolveError),
    /// Reading or parsing an import map failed.
    ImportMap(ImportMapError),
    /// Reading module source from disk failed.
    Io(std::io::Error),
    /// The embedded engine reported an error (or failed to construct).
    Engine(String),
    /// A compiled program's `fetch` export could not be bound, and why.
    Bind(String),
    /// A downloaded module could not be loaded or does not match this build.
    Module(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::EngineDisabled => {
                write!(
                    f,
                    "rt-core was built without the `engine` feature; cannot run JS"
                )
            }
            Error::Resolve(e) => write!(f, "{e}"),
            Error::ImportMap(e) => write!(f, "{e}"),
            Error::Io(e) => write!(f, "io error: {e}"),
            Error::Engine(e) => write!(f, "engine error: {e}"),
            Error::Bind(reason) => write!(f, "cannot serve this program: {reason}"),
            Error::Module(reason) => write!(f, "module error: {reason}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Resolve(e) => Some(e),
            Error::ImportMap(e) => Some(e),
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<ResolveError> for Error {
    fn from(e: ResolveError) -> Self {
        Error::Resolve(e)
    }
}

impl From<ImportMapError> for Error {
    fn from(e: ImportMapError) -> Self {
        Error::ImportMap(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

// ---------------------------------------------------------------------------
// Default (no engine): a lightweight stub with the same public surface.
// ---------------------------------------------------------------------------

/// Placeholder for the embedded runtime, used when the crate is built without
/// `--features engine`.
///
/// It exposes the same surface as the real runtime — [`Runtime::try_new`],
/// [`Runtime::new`], [`Runtime::root`], [`Runtime::resolve`] and
/// [`Runtime::run`] — so callers do not have to be feature-aware. [`resolve`](Runtime::resolve)
/// works (it is pure Rust); [`run`](Runtime::run) returns [`Error::EngineDisabled`].
#[cfg(not(feature = "engine-core"))]
#[derive(Debug)]
pub struct Runtime {
    root: PathBuf,
    import_map: ImportMap,
}

#[cfg(not(feature = "engine-core"))]
impl Runtime {
    /// Create a stub runtime rooted at the project root (the directory holding
    /// `js/` and `vendor/`). Fails only when `<root>/importmap.json` exists and
    /// is malformed.
    pub fn try_new(root: impl Into<PathBuf>) -> Result<Self, Error> {
        let root = root.into();
        let import_map = ImportMap::load_root(&root)?;
        Ok(Self { root, import_map })
    }

    /// Like [`Runtime::try_new`], but panics on failure (a malformed root
    /// import map).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::try_new(root).expect("failed to load the import map")
    }

    /// The project root this runtime resolves `rt:` modules against.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a specifier to an absolute module URL (file: or http(s):).
    pub fn resolve(&self, specifier: &str) -> Result<String, Error> {
        Ok(resolve_specifier(
            &self.root,
            &self.import_map,
            specifier,
            "",
        )?)
    }

    /// Execute an ESM entry point. Unavailable without the engine.
    pub fn run(&mut self, _entry: &str) -> Result<(), Error> {
        Err(Error::EngineDisabled)
    }
}

// ---------------------------------------------------------------------------
// Engine build: the real deno_core embedding.
// ---------------------------------------------------------------------------

#[cfg(feature = "engine-core")]
pub use engine::{
    alloc_cell, set_cell, InspectorOptions, Runtime, RuntimeOptions, TestSettings, TestSize,
    BINDER, SIZE_NAMES,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn root() -> &'static Path {
        Path::new("/repo")
    }

    #[test]
    fn engine_pins_are_exact() {
        assert!(ENGINE_PIN.starts_with('='), "engine pin must be exact");
        assert!(V8_PIN.starts_with('='), "v8 pin must be exact");
    }

    #[test]
    fn frozen_drain_op_names_match_the_base_crates() {
        // rt-core registers the ops by these exact names (the `#[op2]` fn name
        // is the JS-visible name); if a base crate renames one, this fails
        // loudly instead of the engine silently registering nothing.
        assert_eq!(rt_signals::ops::OP_DRAIN, "op_sig_drain");
        assert_eq!(rt_ring::ops::OP_DRAIN, "op_ring_drain");
        for op in rt_ring::ops::ALL {
            assert!(!op.contains("poll"), "ring op must say drain: {op}");
        }
    }

    #[test]
    fn rt_scheme_resolves() {
        assert_eq!(module_path("rt:signals"), Some("js/rt/signals.js"));
        assert_eq!(module_path("rt:bus"), Some("js/rt/bus.js"));
        assert_eq!(module_path("rt:pubsub"), Some("js/rt/pubsub.js"));
        assert_eq!(module_path("rt:cells"), Some("js/rt/cells.js"));
        assert_eq!(module_path("rt:cloud"), Some("js/rt/cloud.js"));
        assert_eq!(module_path("rt:apps"), Some("js/rt/apps.js"));
        assert_eq!(module_path("rt:deploy"), Some("js/rt/deploy.js"));
        assert_eq!(module_path("rt:gateway"), Some("js/rt/gateway.js"));
        assert_eq!(module_path("rt:std"), Some("js/rt/std.js"));
        // Every API track maps to its own `js/rt/<track>.js` (contracts.md §3).
        assert_eq!(module_path("rt:net"), Some("js/rt/net.js"));
        assert_eq!(module_path("rt:http"), Some("js/rt/http.js"));
        assert_eq!(module_path("rt:quic"), Some("js/rt/quic.js"));
        assert_eq!(module_path("rt:io"), Some("js/rt/io.js"));
        assert_eq!(module_path("rt:secrets"), Some("js/rt/secrets.js"));
        assert_eq!(module_path("rt:auth"), Some("js/rt/auth.js"));
        assert_eq!(module_path("rt:systemd"), Some("js/rt/systemd.js"));
        assert_eq!(module_path("rt:os"), Some("js/rt/os.js"));
        assert_eq!(module_path("rt:desktop"), Some("js/rt/desktop.js"));
        assert_eq!(module_path("rt:x11"), Some("js/rt/x11.js"));
        assert_eq!(module_path("rt:x11/wire.js"), Some("js/rt/x11/wire.js"));
        assert_eq!(module_path("rt:x11/server"), Some("js/rt/x11/server.js"));
        assert_eq!(
            module_path("rt:x11/server/connection.js"),
            Some("js/rt/x11/server/connection.js")
        );
        assert_eq!(
            module_path("rt:x11/server/dispatch.js"),
            Some("js/rt/x11/server/dispatch.js")
        );
        assert_eq!(
            module_path("rt:x11/server/state.js"),
            Some("js/rt/x11/server/state.js")
        );
        assert_eq!(
            module_path("rt:x11/server/resources.js"),
            Some("js/rt/x11/server/resources.js")
        );
        assert_eq!(
            module_path("rt:x11/server/windows.js"),
            Some("js/rt/x11/server/windows.js")
        );
        assert_eq!(
            module_path("rt:x11/server/extensions.js"),
            Some("js/rt/x11/server/extensions.js")
        );
        assert_eq!(
            module_path("rt:x11/server/core/index.js"),
            Some("js/rt/x11/server/core/index.js")
        );
        assert_eq!(
            module_path("rt:x11/server/core/windows.js"),
            Some("js/rt/x11/server/core/windows.js")
        );
        assert_eq!(
            module_path("rt:x11/server/ctx.js"),
            Some("js/rt/x11/server/ctx.js")
        );
        assert_eq!(
            module_path("rt:x11/server/protocol/opcodes.js"),
            Some("js/rt/x11/server/protocol/opcodes.js")
        );
        assert_eq!(
            module_path("rt:x11/server/protocol/setup.js"),
            Some("js/rt/x11/server/protocol/setup.js")
        );
        assert_eq!(
            module_path("rt:x11/server/ext/index.js"),
            Some("js/rt/x11/server/ext/index.js")
        );
        assert_eq!(
            module_path("rt:x11/server/ext/dri3.js"),
            Some("js/rt/x11/server/ext/dri3.js")
        );
        assert_eq!(
            module_path("rt:x11/server/ext/render-paint.js"),
            Some("js/rt/x11/server/ext/render-paint.js")
        );
        assert_eq!(
            module_path("rt:x11/server/ext/xinput.js"),
            Some("js/rt/x11/server/ext/xinput.js")
        );
        assert_eq!(module_path("rt:async"), Some("js/rt/async.js"));
        assert_eq!(module_path("rt:workers"), Some("js/rt/workers.js"));
        assert_eq!(module_path("rt:ffi"), Some("js/rt/ffi.js"));
        assert_eq!(module_path("rt:ui"), Some("js/rt/ui.js"));
        assert_eq!(module_path("rt:ui/gpui"), Some("js/rt/ui/gpui.js"));
        assert_eq!(
            module_path("rt:ui/webview"),
            Some("js/rt/ui/webview_window.js")
        );
        assert_eq!(module_path("rt:gpui"), Some("js/rt/gpui.js"));
        assert_eq!(module_path("rt:dev"), Some("js/rt/dev.js"));
        assert_eq!(module_path("rt:service"), Some("js/rt/service.js"));
        assert_eq!(module_path("rt:acme"), Some("js/rt/acme.js"));
        assert_eq!(module_path("rt:repl"), Some("js/rt/repl.js"));
        assert_eq!(module_path("test:runner"), Some("js/rt/test/runner.js"));
        assert_eq!(module_path("rt:nope"), None);
    }

    #[test]
    fn rt_specifier_resolves_to_file_url() {
        let map = ImportMap::new();
        assert_eq!(
            resolve_specifier(root(), &map, "rt:signals", "").unwrap(),
            "file:///repo/js/rt/signals.js"
        );
        assert_eq!(
            resolve_specifier(root(), &map, "rt:std", "").unwrap(),
            "file:///repo/js/rt/std.js"
        );
        assert_eq!(
            resolve_specifier(root(), &map, "rt:nope", ""),
            Err(ResolveError::UnknownRtSpecifier("rt:nope".to_string()))
        );
    }

    #[test]
    fn absolute_urls_pass_through() {
        let map = ImportMap::new();
        assert_eq!(
            resolve_specifier(root(), &map, "https://example.com/a.js", "").unwrap(),
            "https://example.com/a.js"
        );
        assert_eq!(
            resolve_specifier(root(), &map, "data:text/javascript,1", "").unwrap(),
            "data:text/javascript,1"
        );
    }

    #[test]
    fn import_map_exact_and_prefix() {
        let mut map = ImportMap::new();
        map.insert("lodash", "https://cdn.example/lodash.js");
        map.insert("std/", "https://cdn.example/std/");

        assert_eq!(
            resolve_specifier(root(), &map, "lodash", "").unwrap(),
            "https://cdn.example/lodash.js"
        );
        assert_eq!(
            resolve_specifier(root(), &map, "std/foo.js", "").unwrap(),
            "https://cdn.example/std/foo.js"
        );
        // A prefix entry must not swallow an unrelated specifier. (With a
        // referrer present, an unmapped bare specifier is an error; with an
        // empty referrer it is a root-relative main module, tested elsewhere.)
        assert_eq!(
            resolve_specifier(root(), &map, "other/x.js", "file:///repo/js/rt/std.js"),
            Err(ResolveError::UnknownBareSpecifier("other/x.js".to_string()))
        );
    }

    #[test]
    fn relative_specifiers_resolve_against_referrer() {
        let map = ImportMap::new();
        let base = "file:///repo/js/rt/std.js";

        assert_eq!(
            resolve_specifier(root(), &map, "./signals.js", base).unwrap(),
            "file:///repo/js/rt/signals.js"
        );
        assert_eq!(
            resolve_specifier(
                root(),
                &map,
                "../../vendor/signals-core/signals-core.mjs",
                base
            )
            .unwrap(),
            "file:///repo/vendor/signals-core/signals-core.mjs"
        );
        // A bare specifier with a referrer is an error.
        assert_eq!(
            resolve_specifier(root(), &map, "nope", base),
            Err(ResolveError::UnknownBareSpecifier("nope".to_string()))
        );
    }

    #[test]
    fn main_path_is_root_relative() {
        let map = ImportMap::new();
        assert_eq!(
            resolve_specifier(root(), &map, "js/test/signals.smoke.js", "").unwrap(),
            "file:///repo/js/test/signals.smoke.js"
        );
    }

    #[test]
    fn one_drain_yields_one_batch() {
        let mut signals = rt_signals::Signals::new();
        let cell = signals.alloc(0u32);
        signals.set(cell, 1u32);
        signals.set(cell, 2u32);
        // A source may also push directly into the buffer.
        signals.buffer().push(rt_signals::Update {
            cell: 7,
            version: 1,
        });

        let batch = poll_drain(&mut signals);
        assert_eq!(batch.len(), 3, "one drain yields the whole tick's batch");
        assert_eq!(batch[0], rt_signals::Update { cell, version: 1 });
        assert_eq!(batch[1], rt_signals::Update { cell, version: 2 });
        assert_eq!(
            batch[2],
            rt_signals::Update {
                cell: 7,
                version: 1
            }
        );

        assert!(
            poll_drain(&mut signals).is_empty(),
            "a second drain in the same tick yields nothing"
        );
    }

    #[cfg(not(feature = "engine-core"))]
    #[test]
    fn stub_runtime_surface() {
        let rt = Runtime::new("/repo");
        assert_eq!(rt.root(), Path::new("/repo"));
        assert_eq!(rt.resolve("rt:std").unwrap(), "file:///repo/js/rt/std.js");
        assert!(matches!(
            Runtime::new("/repo").run("rt:std"),
            Err(Error::EngineDisabled)
        ));
    }
}
