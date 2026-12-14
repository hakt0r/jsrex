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

mod runtime;
pub(crate) use runtime::*;
