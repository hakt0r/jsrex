//! The worker-side execution hook.
//!
//! A [`WorkerBody`] is what actually runs on the worker's OS thread. The base
//! crate ships one implementation, [`ModuleBody`], which runs a jsrex module
//! through `rt-core`; every test in this crate uses a small stub body instead,
//! which keeps the whole worker/thread/channel layer testable **without
//! `deno_core`**.

use std::any::Any;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError, SendError, Sender};
use std::time::Duration;

use rt_async::AbortSignal;
use rt_core::{Assets, ImportMap};

use crate::Message;

/// Everything a running worker body can touch.
///
/// `inbound` and `outbound` are plain channels — not an `EventEmitter` and not
/// a signal. That is deliberate: message passing is point-to-point and ordered,
/// so a channel is the right shape. The *parent's* view of arrivals is what
/// becomes a signal (see [`crate::WorkerHost`]).
pub struct WorkerContext {
    /// Messages posted by the parent, in order. Ends when the parent drops the
    /// worker or asks it to stop.
    pub inbound: Receiver<Message>,
    /// Post a message to the parent.
    pub outbound: Sender<Message>,
    /// Fires when the parent asks the worker to stop (part of the shutdown
    /// cascade). A body that is not blocked on `inbound` can observe this to
    /// exit promptly.
    pub signal: AbortSignal,
}

impl WorkerContext {
    /// Block for the next inbound message.
    pub fn recv(&self) -> Result<Message, RecvError> {
        self.inbound.recv()
    }

    /// Block for the next inbound message, up to `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Message, RecvTimeoutError> {
        self.inbound.recv_timeout(timeout)
    }

    /// Post a message to the parent.
    pub fn post(&self, message: Message) -> Result<(), SendError<Message>> {
        self.outbound.send(message)
    }

    /// Whether the parent has asked this worker to stop.
    pub fn is_stopping(&self) -> bool {
        self.signal.is_aborted()
    }
}

/// The worker-side body: runs on the worker's own OS thread.
///
/// Implemented for any `FnOnce(WorkerContext)`, so a trivial worker is just a
/// closure. A body should return once `inbound` ends or `signal` fires; the
/// parent's shutdown closes `inbound` so a blocked body unblocks.
pub trait WorkerBody: Send + 'static {
    /// Run to completion on the worker thread.
    fn run(self: Box<Self>, ctx: WorkerContext);
}

impl<F> WorkerBody for F
where
    F: FnOnce(WorkerContext) + Send + 'static,
{
    fn run(self: Box<Self>, ctx: WorkerContext) {
        (*self)(ctx)
    }
}

/// A startup failure reported by the default module body, posted to the parent
/// as a message so a spawn that fails after the thread started is observable.
#[derive(Debug, Clone)]
pub struct WorkerStartupError {
    pub message: String,
}

impl std::fmt::Display for WorkerStartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "worker startup failed: {}", self.message)
    }
}

impl std::error::Error for WorkerStartupError {}

/// The default body: run a jsrex module through `rt-core` on this worker thread.
///
/// With `rt-core`'s `engine` feature off (the default) the runtime cannot run
/// JS, so this body reports a [`WorkerStartupError`] and exits. With the engine
/// on, it runs the module to completion.
pub struct ModuleBody {
    specifier: String,
    root: PathBuf,
    import_map: Option<ImportMap>,
    assets: Assets,
}

impl ModuleBody {
    /// A body that runs `specifier` rooted at `root`.
    pub fn new(specifier: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self {
            specifier: specifier.into(),
            root: root.into(),
            import_map: None,
            assets: Assets::EMPTY,
        }
    }

    /// Attach the bundle-local import map this worker's modules resolve through.
    pub fn with_import_map(mut self, import_map: ImportMap) -> Self {
        self.import_map = Some(import_map);
        self
    }

    /// Serve this worker's built-in modules from `assets` instead of disk.
    pub fn with_assets(mut self, assets: Assets) -> Self {
        self.assets = assets;
        self
    }
}

impl WorkerBody for ModuleBody {
    fn run(self: Box<Self>, ctx: WorkerContext) {
        run_module(self, ctx);
    }
}

/// Default (no engine): the runtime cannot run JS, so report a startup error.
#[cfg(not(feature = "engine-core"))]
fn run_module(body: Box<ModuleBody>, ctx: WorkerContext) {
    let _ = ctx.post(Box::new(WorkerStartupError {
        message: format!(
            "rt-workers was built without the `engine` feature; cannot run {} (root {})",
            body.specifier,
            body.root.display()
        ),
    }));
}

/// Engine build: run the module on a fresh jsrex runtime on this worker thread,
/// with the `rt-workers` extension wired to this worker's `parentPort` channels.
///
/// The worker runtime starts out with only the workers extension (plus whatever
/// `rt-core` composes), so a worker can use `parentPort`, spawn nested workers
/// and import `rt:` modules — but not `rt-ui`, which sits above `rt-core` and is
/// composed by the top-level binary, not by `rt-workers`.
///
/// The parent's stop signal is wired to V8 execution termination, so a worker
/// stuck in a JS loop (`while (true) {}`) is interrupted and `run` returns
/// instead of wedging the parent's `shutdown`.
#[cfg(feature = "engine-core")]
fn run_module(body: Box<ModuleBody>, ctx: WorkerContext) {
    let WorkerContext {
        inbound,
        outbound,
        signal,
    } = ctx;

    let error_tx = outbound.clone();
    let mut inner = crate::engine::WorkerInner::worker(body.root.clone(), inbound, outbound)
        .assets(body.assets);
    if let Some(import_map) = body.import_map.clone() {
        inner = inner.import_map(import_map);
    }
    let extension = crate::engine::extension(inner);

    let mut options = rt_core::RuntimeOptions::new(&body.root)
        .extension(extension)
        .assets(body.assets);
    if let Some(import_map) = body.import_map {
        options = options.import_map(import_map);
    }

    let mut runtime = match rt_core::Runtime::with_options(options) {
        Ok(runtime) => runtime,
        Err(error) => return crate::engine::report_startup_error(&error_tx, error.to_string()),
    };

    let isolate = runtime.terminate_handle();
    let _terminator = signal.on_abort(move || {
        isolate.terminate_execution();
    });

    if let Err(error) = runtime.run_auto(&body.specifier) {
        if !signal.is_aborted() {
            crate::engine::report_startup_error(&error_tx, error.to_string());
        }
    }
}

/// A worker's configuration: a name (for the OS thread) and its body.
pub struct WorkerSpec {
    pub(crate) name: Option<String>,
    pub(crate) body: Box<dyn WorkerBody>,
}

impl WorkerSpec {
    /// A worker running `body` on a thread with no explicit name.
    pub fn new(body: impl WorkerBody) -> Self {
        Self {
            name: None,
            body: Box::new(body),
        }
    }

    /// A named worker; the name is applied to the OS thread.
    pub fn script(name: impl Into<String>, body: impl WorkerBody) -> Self {
        Self {
            name: Some(name.into()),
            body: Box::new(body),
        }
    }

    /// A worker that runs the module at `specifier`, rooted at `root`.
    pub fn module(specifier: impl Into<String>, root: impl Into<PathBuf>) -> Self {
        Self::new(ModuleBody::new(specifier, root))
    }

    /// A worker that runs `specifier` through `import_map`.
    pub fn module_with_map(
        specifier: impl Into<String>,
        root: impl Into<PathBuf>,
        import_map: ImportMap,
    ) -> Self {
        Self::new(ModuleBody::new(specifier, root).with_import_map(import_map))
    }

    /// Override the body's name.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
}

impl std::fmt::Debug for WorkerSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerSpec")
            .field("name", &self.name)
            .finish()
    }
}

/// Downcast helper: borrow a message as `T`, if it is one.
pub fn downcast_ref<T: Any>(message: &Message) -> Option<&T> {
    message.downcast_ref::<T>()
}
