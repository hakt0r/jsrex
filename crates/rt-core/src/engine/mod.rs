//! The real `deno_core` embedding, compiled only with `--features engine`.
//!
//! This is intentionally thin: one [`Runtime`] owns a Tokio reactor, a
//! `deno_core::JsRuntime`, the `rt:` ESM loader, and the reactor-backed
//! [`RuntimeState`]. Child modules split it by concern: op handlers ([`ops`]),
//! server ([`server`]), arena bridge ([`arena`]), bootstrap ([`boot`]).
use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use deno_core::v8;
use deno_core::{JsRuntime, ModuleSpecifier, PollEventLoopOptions};

use rt_io::{EnvSignal, FileSignal};
use rt_os::{MetricsSource, OsRuntime};
use rt_ring::{ArenaId, BufRef, Completion, Op, OpId, Reactor};
use rt_signals::{shared::SharedWatch, CellId, Signals, TimerSource};

use crate::{resolve_specifier, Assets, Error, ImportMap};

use boot::BOOTSTRAP_JS;
use extensions::compose;
use loader::RtModuleLoader;
use ops::ring::ReactorSource;
use server::{AcceptPool, NetServer};

pub use binder::BINDER;

mod arena;
pub(crate) mod binder;
mod boot;
mod bridge;
mod extensions;
mod forward;
mod inspector;
mod loader;
mod loader_net;
mod ops;
mod options;
mod plugin;
mod repl;
mod server;
mod test;
mod test_size;
mod test_support;
mod watchdog;

pub use test_size::{TestSize, SIZE_NAMES};
pub use test_support::TestSettings;
mod wire;

pub use bridge::{alloc_cell, set_cell};
pub(crate) use bridge::{BufRefArg, Submitted};
pub use options::{InspectorOptions, RuntimeOptions};

/// Ring size: one reactor per runtime thread, and the ring's completion queue
/// must hold a full tick's worth of completions — roughly one per live
/// connection (a `Recv` CQE plus a `Send` CQE). Sized below that, the CQ
/// overflows and throughput collapses past the ring size (a 64-entry ring fell
/// off a cliff between 64 and 96 concurrent connections). The kernel charges a
/// ring's SQ/CQ against `RLIMIT_MEMLOCK`, but only ~96 KiB at this size, which is
/// negligible even when a test run (`--test-threads` parallelism) or a
/// `serve({ threads })` pool boots many reactors at once. A full *submission*
/// queue is harmless: `rt-ring`'s batching `push` flushes first, so no op is
/// lost; only the CQ needs headroom.
pub(crate) const RING_ENTRIES: u32 = 256;

/// Receive ring geometry. The receive arena is registered first (in
/// `RuntimeState::try_new`) so socket `recv` inherits it as the provided-buffer
/// ring. The count covers the peak concurrent packet fan-out (one buffer per
/// armed multishot `Recv`), doubled because a receive ref is held for a whole
/// tick (CONTRACTS §7); too small a ring makes the kernel terminate surplus
/// recvs with `-ENOBUFS`, which `NetServer::tick` re-arms.
///
/// UDP does **not** share this pool: `Op::RecvMsg` draws a dedicated buffer
/// group sized for a full datagram (see `rt-net`'s `UDP_RECV_SLOT`), so a large
/// datagram is not truncated and `RECV_SLOT × RECV_COUNT` stays sized for TCP.
pub(crate) const RECV_SLOT: usize = 8_192;

/// Sized for the peak fan-out of armed multishot recvs: the listener's
/// connections **plus** every outbound proxy client session, which share this
/// ring. Each slot is registered memory, and every runtime (including app
/// workers) registers one, so this stays at 8 MiB per runtime; a dedicated
/// client-side buffer group is the follow-up that would let the listener grow
/// independently.
pub(crate) const RECV_COUNT: usize = 1_024;

/// Transmit arena for the rt-core server (responses/SSE frames are built here).
pub(crate) const TX_SLOT: usize = 16_384;

pub(crate) const TX_COUNT: usize = 256;

/// Scratch arena behind the low-level `op_ring_read`.
pub(crate) const READ_SLOT: usize = 65_536;

pub(crate) const READ_COUNT: usize = 4;

/// `-ENOBUFS` (Linux). A multishot `Recv` terminated because the provided-buffer
/// ring had no free buffer; the connection is still healthy and must be re-armed.
pub(crate) const ENOBUFS: i32 = 105;

/// `Reactor::new` adds the internal statx arena as id 0, so the first *user*
/// arena — the receive arena registered in `RuntimeState::new` — is id 1.
pub(crate) const RECV_ARENA_ID: ArenaId = 1;

/// Everything the ops need, owned by the `OpState`.
pub(crate) struct RuntimeState {
    /// The native cell registry + per-thread update buffer.
    signals: Signals,
    /// The one reactor per runtime thread.
    reactor: Arc<Reactor>,
    ring: ReactorSource,
    /// OS watchers: `timeSignal` (own timers below), `procSignal`, `onSignal`.
    os: OsRuntime,
    /// Pure `TimerSource`s behind `op_os_time_signal` (rt-signals, no ring slot).
    timers: Vec<TimerSource>,
    /// Runtime metrics cells, published once per tick.
    metrics: Option<MetricsSource>,
    /// `fileSignal` watchers, keyed by the cell they write into.
    files: HashMap<CellId, FileSignal>,
    /// `envSignal` watchers, keyed by the cell they write into.
    envs: HashMap<CellId, EnvSignal>,
    shared: Vec<SharedWatch>,
    /// Membership on the process-wide zero-copy bus (`rt-bus`), once joined.
    bus: Option<rt_bus::MemberId>,
    /// The bus arena this runtime hands to JS, cached so a shared byte signal
    /// and `busArena()` expose the same `SharedArrayBuffer`.
    bus_arena: Option<v8::Global<v8::SharedArrayBuffer>>,
    /// Bound HTTP servers, keyed by the id handed to JS.
    servers: HashMap<u32, NetServer>,
    /// Acceptor thread pools behind `serve({ threads })`, keyed by server id.
    accept_pools: HashMap<u32, AcceptPool>,
    next_server: u32,
    /// The sources compiled into this runtime (built-ins + a compiled bundle).
    assets: Assets,
    /// The main module's absolute URL (see `op_core_entry`); `None` before `run`.
    entry: Option<String>,
    /// The script arguments behind `op_os_args` (entry first); empty by default.
    argv: Vec<String>,
    /// Bound HTTPS servers (Track K), keyed by the id handed to JS.
    http_servers: HashMap<u32, rt_http::Server>,
    next_http: u32,
    /// `FileSignal` watches backing HTTPS auto-reload, keyed by server id.
    http_file_watches: HashMap<u32, Vec<CellId>>,
    /// Last-seen contents per watched file cell, to detect a change each tick.
    http_watch_seen: HashMap<CellId, Option<BufRef>>,
    /// HTTP/3 servers + in-flight clients (Track K); ticked by `drain_route`.
    quic: ops::quic::QuicState,
    completions: Vec<Completion>,
    /// Durable cells.
    cells: ops::cells::CellsState,
    scopes: HashMap<u32, rt_async::Scope>,
    waitgroups: HashMap<u32, rt_async::WaitGroup>,
    semaphores: HashMap<u32, rt_async::Semaphore>,
    permits: HashMap<u32, rt_async::Permit>,
    locks: ops::web::locks::LocksState,
    next_handle: u32,
    /// `arena id` → (backing pointer, cached `ArrayBuffer`). The pointer is
    /// checked on every lookup so a recycled id never serves stale pages.
    arena_buffers: HashMap<ArenaId, (usize, v8::Global<v8::ArrayBuffer>)>,
    http_pinned: HashMap<ArenaId, v8::Global<v8::Value>>,
    forwarded: HashMap<u32, tokio::sync::oneshot::Sender<forward::ForwardedResponse>>,
    /// Mock registry, virtual modules and the current test report (`test:`).
    test: test_support::TestSupport,
}

impl RuntimeState {
    pub(crate) fn try_new(
        reactor: Arc<Reactor>,
        assets: Assets,
        test: test_support::TestSupport,
    ) -> io::Result<Self> {
        // The first user arena becomes `rt-ring`'s provided-buffer recv source.
        let _recv = reactor.register_arena(RECV_SLOT, RECV_COUNT)?;
        debug_assert_eq!(_recv, RECV_ARENA_ID);
        watchdog::start();
        watchdog::register(&reactor);
        let os = OsRuntime::new(Arc::clone(&reactor));
        Ok(Self {
            signals: Signals::new(),
            ring: ReactorSource::new(Arc::clone(&reactor)),
            reactor,
            os,
            timers: Vec::new(),
            metrics: None,
            files: HashMap::new(),
            envs: HashMap::new(),
            shared: Vec::new(),
            bus: None,
            bus_arena: None,
            servers: HashMap::new(),
            accept_pools: HashMap::new(),
            next_server: 1,
            assets,
            entry: None,
            argv: Vec::new(),
            http_servers: HashMap::new(),
            next_http: 1,
            http_file_watches: HashMap::new(),
            http_watch_seen: HashMap::new(),
            quic: ops::quic::QuicState::new(),
            completions: Vec::new(),
            cells: ops::cells::CellsState::new(),
            scopes: HashMap::new(),
            waitgroups: HashMap::new(),
            semaphores: HashMap::new(),
            permits: HashMap::new(),
            locks: ops::web::locks::LocksState::default(),
            next_handle: 1,
            arena_buffers: HashMap::new(),
            http_pinned: HashMap::new(),
            forwarded: HashMap::new(),
            test,
        })
    }

    pub(crate) fn submit(&mut self, op: Op) -> io::Result<(OpId, CellId)> {
        self.ring.submit(&mut self.signals, op)
    }

    /// Whether nothing is left that the JS loop must pump: no bound listener,
    /// watcher, timer, in-flight client, or accepted child process. An unsettled
    /// reactor op counts as work: a `serve()` whose bind is still in flight has
    /// not registered yet, and exiting the loop there leaves a listener nobody
    /// accepts on.
    pub(crate) fn is_idle(&self) -> bool {
        self.reactor.in_flight() == 0
            // A subscriber is a readiness source of its own: the loop must keep
            // draining so arrivals are applied on the tick.
            && !self.bus.is_some_and(rt_bus::subscribed)
            && self.servers.is_empty()
            && self.accept_pools.is_empty()
            && self.http_servers.is_empty()
            && self.files.is_empty()
            && self.envs.is_empty()
            && self.timers.is_empty()
            && self.shared.is_empty()
            && self.metrics.is_none()
            && self.forwarded.is_empty()
            && self.scopes.is_empty()
            && self.waitgroups.is_empty()
            && self.semaphores.is_empty()
            && self.os.is_idle()
            && self.quic.is_empty()
    }

    pub(crate) fn alloc_handle(&mut self) -> u32 {
        let id = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        id
    }
}

/// The embedded runtime: a Tokio reactor, a `deno_core::JsRuntime`, and the
/// `rt:` loader. One reactor per runtime thread, owned by the `OpState`.
pub struct Runtime {
    tokio: tokio::runtime::Runtime,
    js: JsRuntime,
    root: PathBuf,
    import_map: ImportMap,
    assets: Assets,
    inspector: Option<InspectorOptions>,
    /// Bind the entry's `fetch` when the loop would go idle. Only a compiled
    /// program sets this; `jsrex run`, `deploy` and every worker leave it unset.
    serve: bool,
}

impl Runtime {
    /// Construct the runtime rooted at the project root, with no extra
    /// extensions. See [`Runtime::with_options`].
    pub fn try_new(root: impl Into<PathBuf>) -> Result<Self, Error> {
        Self::with_options(RuntimeOptions::new(root))
    }

    /// Construct the runtime with extra extensions (for crates above `rt-core`).
    pub fn with_extensions(
        root: impl Into<PathBuf>,
        extensions: Vec<deno_core::Extension>,
    ) -> Result<Self, Error> {
        let mut options = RuntimeOptions::new(root);
        options.extensions = extensions;
        Self::with_options(options)
    }

    /// Construct the runtime from [`RuntimeOptions`].
    ///
    /// The reactor is built **eagerly**, inside the Tokio runtime context this
    /// method establishes, and handed to the `OpState`. If it cannot be built
    /// (kernel too old, no io_uring) construction fails with a clear error
    /// rather than deferring to a panic later.
    pub fn with_options(options: RuntimeOptions) -> Result<Self, Error> {
        ignore_sigpipe();
        plugin::begin_instance();
        crate::trace::install();
        let RuntimeOptions {
            root,
            extensions,
            ca_cert,
            inspector,
            attachable,
            import_map,
            assets,
            modules,
        } = options;
        let import_map = match import_map {
            Some(map) => map,
            None => ImportMap::load_root(&root)?,
        };
        let client = module_client(ca_cert.as_deref())?;
        let reactor_slot = Rc::new(RefCell::new(None));
        let test = test_support::TestSupport::new(root.clone(), import_map.clone());
        let loader = Rc::new(RtModuleLoader {
            root: root.clone(),
            import_map: import_map.clone(),
            assets,
            reactor: Rc::clone(&reactor_slot),
            client,
            cache: Rc::new(RefCell::new(HashMap::new())),
            mocks: Rc::clone(&test.mocks),
            virtuals: Rc::clone(&test.virtuals),
        });

        let tokio = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(Error::Io)?;

        // rt-core's built-in extensions first, then any injected by the caller,
        // then the installed modules. Modules must be registered before
        // `JsRuntime::new`: deno_core has no post-init op registration.
        let modules = plugin::extension(assets, modules)?;
        let all = compose(extensions, modules);

        let js;
        {
            let _guard = tokio.enter();
            let reactor = Arc::new(Reactor::new(RING_ENTRIES).map_err(Error::Io)?);
            *reactor_slot.borrow_mut() = Some(Arc::clone(&reactor));

            let deno_options = deno_core::RuntimeOptions {
                module_loader: Some(loader),
                extensions: all,
                inspector: inspector.is_some(),
                ..Default::default()
            };
            apply_v8_flags();
            JsRuntime::init_platform(None);
            let mut runtime =
                JsRuntime::try_new(deno_options).map_err(|e| Error::Engine(e.to_string()))?;
            if attachable || inspector.is_some() {
                runtime.maybe_init_inspector();
                let handle = crate::engine::ops::inspect::InspectorHandle(runtime.inspector());
                runtime.op_state().borrow_mut().put(handle);
            }
            let state = RuntimeState::try_new(reactor, assets, test).map_err(Error::Io)?;
            runtime.op_state().borrow_mut().put(state);
            js = runtime;
        }

        Ok(Self {
            tokio,
            js,
            root,
            import_map,
            assets,
            inspector,
            serve: false,
        })
    }

    /// Arm [`binder::bind`]: after the entry's top level settles, bind its
    /// `fetch` export if nothing is serving. `jsrex compile` sets this on every
    /// program it writes; nothing else does, so a gateway entry never listens.
    pub fn set_binder(&mut self) {
        self.serve = true;
    }

    /// Like [`Runtime::try_new`], but panics on failure.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::try_new(root).expect("failed to initialize the jsrex runtime")
    }

    /// Set the arguments `op_os_args` reports; the entry path comes first.
    pub fn set_args(&mut self, args: Vec<String>) {
        self.js
            .op_state()
            .borrow_mut()
            .borrow_mut::<RuntimeState>()
            .argv = args;
    }

    /// Publish `value` as a JSON-encoded string on `globalThis[name]`, before
    /// the entry module runs.
    pub fn set_global(&mut self, name: &str, value: &str) -> Result<(), Error> {
        let source = format!("globalThis[{name:?}] = {value:?}");
        self.js
            .execute_script("jsrex:internal/global", source)
            .map_err(|e| Error::Engine(e.to_string()))?;
        Ok(())
    }

    /// The project root this runtime resolves `rt:` modules against.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The sources compiled into this runtime, if any.
    pub fn assets(&self) -> Assets {
        self.assets
    }

    /// Resolve a specifier to an absolute module URL.
    pub fn resolve(&self, specifier: &str) -> Result<String, Error> {
        Ok(resolve_specifier(
            &self.root,
            &self.import_map,
            specifier,
            "",
        )?)
    }

    /// A thread-safe handle that can interrupt a script currently executing on
    /// this runtime (V8 `terminate_execution`), and cancel that interruption
    /// afterwards. `rt-workers` uses it to stop a worker whose JS will not return
    /// on its own.
    pub fn terminate_handle(&mut self) -> v8::IsolateHandle {
        self.js.v8_isolate().thread_safe_handle()
    }

    /// Execute an ESM entry point with the built-in modules installed, a basic
    /// `console`, the `core.op` bridge, and timers, driving the event loop on
    /// this runtime's Tokio reactor.
    ///
    /// The module's top level is driven to completion. Live native sources are
    /// **not** pumped after it returns; use [`Runtime::run_auto`] for a server.
    pub fn run(&mut self, entry: &str) -> Result<(), Error> {
        self.run_entry(entry, false)
    }

    /// Like [`Runtime::run`], but the runtime keeps pumping the event loop until
    /// no listener, watcher, timer, or in-flight client is left. This is what
    /// `jsrex run` and every worker thread use, so a module never has to start
    /// the loop by hand.
    pub fn run_auto(&mut self, entry: &str) -> Result<(), Error> {
        self.run_entry(entry, true)
    }

    /// Drive the entry module to completion with the JS loop while deferred
    /// module ops are outstanding. Unlike `run_auto`, this returns as soon as
    /// the module's top level resolves — no native source is kept alive after.
    async fn pump_until_evaluated(
        js: &mut JsRuntime,
        evaluate: impl std::future::Future<Output = Result<(), deno_core::error::CoreError>> + Unpin,
    ) -> Result<(), Error> {
        js.execute_script("jsrex:internal/pin", "globalThis.__jsrexPin()".to_string())
            .map_err(|e| Error::Engine(e.to_string()))?;
        js.execute_script("jsrex:internal/loop", "globalThis.__jsrexRun()".to_string())
            .map_err(|e| Error::Engine(e.to_string()))?;
        js.with_event_loop_promise(evaluate, PollEventLoopOptions::default())
            .await
            .map_err(|e| Error::Engine(e.to_string()))?;
        js.execute_script(
            "jsrex:internal/unpin",
            "globalThis.__jsrexUnpin()".to_string(),
        )
        .map_err(|e| Error::Engine(e.to_string()))?;
        Ok(())
    }

    fn close_idle_clients(js: &JsRuntime) {
        let reactor = {
            let state = js.op_state();
            let state = state.borrow();
            Arc::clone(&state.borrow::<RuntimeState>().reactor)
        };
        rt_http::close_idle(&reactor);
    }

    fn run_entry(&mut self, entry: &str, auto: bool) -> Result<(), Error> {
        let Runtime {
            tokio,
            js,
            root,
            import_map,
            assets: _,
            inspector,
            serve,
        } = self;
        let serve = *serve;

        let url = resolve_specifier(root, import_map, entry, "")?;
        js.op_state()
            .borrow_mut()
            .borrow_mut::<RuntimeState>()
            .entry = Some(url.clone());
        let specifier = ModuleSpecifier::parse(&url).map_err(|e| Error::Engine(e.to_string()))?;

        tokio.block_on(async {
            js.execute_script("jsrex:internal/bootstrap", BOOTSTRAP_JS)
                .map_err(|e| Error::Engine(e.to_string()))?;

            boot::install_globals(js, root, import_map).await?;
            inspector::maybe_start(js, inspector, &url)?;

            let id = js
                .load_main_es_module(&specifier)
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;

            if !auto {
                let evaluate = js.mod_evaluate(id);
                // A deferred module op is invisible to `deno_core`'s event loop,
                // and a suspended top-level await would be reported unresolved.
                // Once one is outstanding, drive the same JS loop `run_auto` uses:
                // it keeps pumping while tasks are pending and stops the moment
                // the module's top level is done.
                if plugin::has_pending() {
                    return Self::pump_until_evaluated(js, evaluate).await;
                }
                js.run_event_loop(PollEventLoopOptions::default())
                    .await
                    .map_err(|e| Error::Engine(e.to_string()))?;
                if plugin::has_pending() {
                    return Self::pump_until_evaluated(js, evaluate).await;
                }
                evaluate.await.map_err(|e| Error::Engine(e.to_string()))?;
                return Ok::<(), Error>(());
            }

            // Top-level code has now run up to its first `await`, so every
            // synchronous `serve`/watcher is registered. Pin the loop while the
            // rest of the module evaluates, so a top-level `await fetch(...)`
            // against this runtime's own server is pumped instead of deadlocked.
            let evaluate = js.mod_evaluate(id);
            js.execute_script("jsrex:internal/pin", "globalThis.__jsrexPin()".to_string())
                .map_err(|e| Error::Engine(e.to_string()))?;
            let driver = js
                .execute_script("jsrex:internal/loop", "globalThis.__jsrexRun()".to_string())
                .map_err(|e| Error::Engine(e.to_string()))?;

            js.with_event_loop_promise(evaluate, PollEventLoopOptions::default())
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;

            // A parked h2 client keeps its recv armed; close those once the
            // module's top level is done so the loop can reach idle.
            Self::close_idle_clients(js);

            // Stay pinned through the binder: unpinning first lets the driver
            // observe the idle loop and exit before the listener exists.
            let bound = if serve {
                let namespace = "(await import(ENTRY)).default ?? await import(ENTRY)"
                    .replace("ENTRY", &js_string(&url));
                binder::bind(js, &namespace, root, import_map).await
            } else {
                Ok(())
            };
            js.execute_script(
                "jsrex:internal/unpin",
                "globalThis.__jsrexUnpin()".to_string(),
            )
            .map_err(|e| Error::Engine(e.to_string()))?;
            bound?;

            // The loop exits on its own once nothing is left to pump.
            let finished = js.resolve(driver);
            js.with_event_loop_promise(finished, PollEventLoopOptions::default())
                .await
                .map_err(|e| Error::Engine(e.to_string()))?;
            Ok::<(), Error>(())
        })
    }
}

/// `value` as a double-quoted JS string literal (JSON string escaping), so a
/// resolved URL never has to survive JavaScript source text. Hoisted above its
/// callers: `binder` owns the same rule for its own source.
pub(crate) fn js_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(unix)]
fn ignore_sigpipe() {
    // A reader that closed its end must surface as EPIPE from the write, not
    // kill the process. Rust ignores SIGPIPE at startup for its own binaries,
    // but an embedding host may have restored the default first.
    // SAFETY: `signal` is called with a constant signal number and `SIG_IGN`;
    // no memory is shared with the handler.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

#[cfg(not(unix))]
fn ignore_sigpipe() {}

fn module_client(ca_cert: Option<&str>) -> Result<rt_http::ClientConfig, Error> {
    match ca_cert {
        Some(pem) => rt_http::client_config_with_ca_pem(pem.as_bytes()).map_err(Error::Io),
        None => Ok(rt_http::client_config()),
    }
}

/// Extra V8 flags from `config.json` `engine.v8Flags`, applied before V8 is
/// initialized. This is the collector-tuning escape hatch (young-generation
/// size, etc.).
fn apply_v8_flags() {
    let flags = rt_paths::strings(&["engine", "v8Flags"]).join(" ");
    if !flags.is_empty() {
        v8::V8::set_flags_from_string(&flags);
    }
}
