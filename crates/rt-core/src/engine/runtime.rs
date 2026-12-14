use super::*;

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
    /// **not** pumped after it returns; use [`Runtime::run_once`] when a
    /// top-level `await` needs the JS loop, and [`Runtime::run_auto`] for a
    /// server.
    pub fn run(&mut self, entry: &str) -> Result<(), Error> {
        self.run_entry(entry, RunMode::Manual)
    }

    /// Execute a one-shot entry point: the JS loop pumps reactor work while the
    /// module's top level is pending, then returns as soon as it settles without
    /// keeping listeners or watchers alive. This is what `jsrex eval` and the
    /// one-shot CLI client commands use.
    pub fn run_once(&mut self, entry: &str) -> Result<(), Error> {
        self.run_entry(entry, RunMode::Once)
    }

    /// Like [`Runtime::run`], but the runtime keeps pumping the event loop until
    /// no listener, watcher, timer, or in-flight client is left. This is what
    /// `jsrex run` and every worker thread use, so a module never has to start
    /// the loop by hand.
    pub fn run_auto(&mut self, entry: &str) -> Result<(), Error> {
        self.run_entry(entry, RunMode::Auto)
    }

    /// Drive the entry module to completion with the JS loop while its top
    /// level is pending, so reactor-backed awaits and deferred module ops
    /// settle instead of parking the runtime. Unlike `run_auto`, this returns
    /// as soon as the module's top level resolves — no native source is kept
    /// alive after.
    pub(crate) async fn pump_until_evaluated(
        js: &mut JsRuntime,
        evaluate: impl std::future::Future<Output = Result<(), deno_core::error::CoreError>> + Unpin,
    ) -> Result<(), Error> {
        js.execute_script("jsrex:internal/pin", "globalThis.__jsrexPin()".to_string())
            .map_err(|e| Error::Engine(e.to_string()))?;
        js.execute_script("jsrex:internal/loop", "globalThis.__jsrexRun()".to_string())
            .map_err(|e| Error::Engine(e.to_string()))?;
        let evaluated = js
            .with_event_loop_promise(evaluate, PollEventLoopOptions::default())
            .await
            .map_err(|e| Error::Engine(e.to_string()));
        let settled = evaluated.and_then(|()| poll_once(js));
        js.execute_script(
            "jsrex:internal/unpin",
            "globalThis.__jsrexUnpin()".to_string(),
        )
        .map_err(|e| Error::Engine(e.to_string()))?;
        settled
    }

    pub(crate) fn close_idle_clients(js: &JsRuntime) {
        let reactor = {
            let state = js.op_state();
            let state = state.borrow();
            Arc::clone(&state.borrow::<RuntimeState>().reactor)
        };
        rt_http::close_idle(&reactor);
    }

    fn run_entry(&mut self, entry: &str, mode: RunMode) -> Result<(), Error> {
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

            match mode {
                RunMode::Manual => {
                    let evaluate = js.mod_evaluate(id);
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
                    return Ok(());
                }
                RunMode::Once => {
                    let evaluate = js.mod_evaluate(id);
                    return Self::pump_until_evaluated(js, evaluate).await;
                }
                RunMode::Auto => {}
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

enum RunMode {
    Manual,
    Once,
    Auto,
}

/// Poll one event-loop turn after `mod_evaluate` resolves. Its future reports
/// `Ok(())` even when the module threw; the rejection is surfaced by the event
/// loop's unhandled-rejection pass, which a single poll runs.
fn poll_once(js: &mut JsRuntime) -> Result<(), Error> {
    let waker = std::task::Waker::noop();
    let mut cx = std::task::Context::from_waker(waker);
    match js.poll_event_loop(&mut cx, PollEventLoopOptions::default()) {
        std::task::Poll::Ready(result) => result.map_err(|e| Error::Engine(e.to_string())),
        std::task::Poll::Pending => Ok(()),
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
pub(crate) fn ignore_sigpipe() {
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
pub(crate) fn ignore_sigpipe() {}


pub(crate) fn module_client(ca_cert: Option<&str>) -> Result<rt_http::ClientConfig, Error> {
    match ca_cert {
        Some(pem) => rt_http::client_config_with_ca_pem(pem.as_bytes()).map_err(Error::Io),
        None => Ok(rt_http::client_config()),
    }
}


/// Extra V8 flags from `config.json` `engine.v8Flags`, applied before V8 is
/// initialized. This is the collector-tuning escape hatch (young-generation
/// size, etc.).
pub(crate) fn apply_v8_flags() {
    let flags = rt_paths::strings(&["engine", "v8Flags"]).join(" ");
    if !flags.is_empty() {
        v8::V8::set_flags_from_string(&flags);
    }
}
