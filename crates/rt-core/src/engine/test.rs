//! `Runtime::run_tests` — the engine side of the test runner.
//!
//! Evaluation order is the whole point:
//!
//! 1. bootstrap and the Web globals;
//! 2. the generated **prelude**, whose lifted `mock.module` factories run and
//!    register their export names with the loader;
//! 3. the test module itself, now linking against proxy modules for every
//!    mocked URL;
//! 4. `__jsrexTestFinish()`, which executes the collected suites and reports.
//!
//! Nothing here prints; the report is JSON handed to the CLI, so a worker's
//! stdout stays machine-readable and parallel workers never interleave output.

use std::path::Path;
use std::time::Duration;

use deno_core::{ModuleSpecifier, PollEventLoopOptions};

use crate::{loader::file_url_to_path, Error};

use super::boot::{install_globals, BOOTSTRAP_JS};
use super::loader::transform_jsx;
use super::test_support::{self, PRELUDE_URL};
use super::{Runtime, RuntimeState};

/// The JS entry point the harness installs on `globalThis`.
const FINISH_SCRIPT: &str = "globalThis.__jsrexTestFinish()";

/// A test module whose top-level `await` (or an import it pulls in) never settles
/// cannot be timed out from JS, because no test has started yet. The worker would
/// hang until the parent gives up, so the engine bounds the wait itself.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

impl Runtime {
    /// Execute one test file and return its JSON report.
    ///
    /// A runtime serves **one** test file: V8 keeps successfully evaluated
    /// modules in its module map, so the isolation the CLI relies on comes from
    /// running each file in its own process. This method is public for callers
    /// that build their own worker, and it resets the mock registry at the start
    /// of a run.
    pub fn run_tests(
        &mut self,
        entry: &str,
        settings: crate::TestSettings,
    ) -> Result<String, Error> {
        let url = self.resolve(entry)?;
        let source = read_test_source(self.root(), self.assets(), &url)?;
        let prelude = test_support::prelude(&url, &source, &settings).map_err(Error::Engine)?;
        let prelude = if url.ends_with(".jsx") {
            transform_jsx(&prelude, Path::new("jsrex-test:prelude"))
                .map_err(|error| Error::Engine(error.to_string()))?
        } else {
            prelude
        };
        self.prepare_test_run(&url, &prelude, settings);
        self.evaluate_test_run(&url)
    }

    fn prepare_test_run(&mut self, url: &str, prelude: &str, settings: crate::TestSettings) {
        let state = self.js.op_state();
        let mut state = state.borrow_mut();
        let runtime = state.borrow_mut::<RuntimeState>();
        runtime.test.reset();
        runtime.test.file = Some(url.to_string());
        runtime.test.settings = settings;
        runtime
            .test
            .virtuals
            .borrow_mut()
            .insert(PRELUDE_URL.to_string(), prelude.to_string());
        runtime.entry = Some(url.to_string());
    }

    fn evaluate_test_run(&mut self, url: &str) -> Result<String, Error> {
        let Runtime {
            tokio,
            js,
            root,
            import_map,
            ..
        } = self;
        let specifier =
            ModuleSpecifier::parse(url).map_err(|error| Error::Engine(error.to_string()))?;
        let prelude = ModuleSpecifier::parse(PRELUDE_URL)
            .map_err(|error| Error::Engine(error.to_string()))?;

        tokio.block_on(async {
            js.execute_script("jsrex:internal/bootstrap", BOOTSTRAP_JS)
                .map_err(engine_error)?;
            install_globals(js, root, import_map).await?;

            evaluate_module(js, &prelude).await?;
            evaluate_guarded(js, &specifier).await?;
            drive(js)?;

            let finish = js
                .execute_script("jsrex:internal/test-finish", FINISH_SCRIPT)
                .map_err(engine_error)?;
            let finished = js.resolve(finish);
            js.with_event_loop_promise(finished, PollEventLoopOptions::default())
                .await
                .map_err(engine_error)?;

            release(js);
            take_report(js)
        })
    }
}

/// Start the reactor pump for the length of the run.
///
/// A test may own a real listener (`serve`, `deployServe`), and a test body that
/// awaits it needs the runtime's own tick — `with_event_loop_promise` only drains
/// `deno_core`'s queue. Without this every in-process HTTP or WebSocket suite
/// deadlocks until its timeout. The pump is dropped with the runtime once the
/// report is taken, so a server a suite forgot to close cannot delay the exit.
///
/// It starts after the module has loaded so a suite that mocks `globalThis.core`
/// is left alone: the pump refuses a replaced bridge.
fn drive(js: &mut deno_core::JsRuntime) -> Result<(), Error> {
    js.execute_script("jsrex:internal/pin", "globalThis.__jsrexPin()".to_string())
        .map_err(engine_error)?;
    js.execute_script("jsrex:internal/loop", "globalThis.__jsrexRun()".to_string())
        .map_err(engine_error)?;
    Ok(())
}

fn release(js: &mut deno_core::JsRuntime) {
    let _ = js.execute_script(
        "jsrex:internal/unpin",
        "globalThis.__jsrexUnpin()".to_string(),
    );
}

async fn evaluate_guarded(
    js: &mut deno_core::JsRuntime,
    specifier: &ModuleSpecifier,
) -> Result<(), Error> {
    match tokio::time::timeout(LOAD_TIMEOUT, evaluate_module(js, specifier)).await {
        Ok(result) => result,
        Err(_) => Err(Error::Engine(format!(
            "{specifier} did not finish evaluating within {}s: a top-level await or an import is stuck",
            LOAD_TIMEOUT.as_secs()
        ))),
    }
}

async fn evaluate_module(
    js: &mut deno_core::JsRuntime,
    specifier: &ModuleSpecifier,
) -> Result<(), Error> {
    let id = js
        .load_side_es_module(specifier)
        .await
        .map_err(engine_error)?;
    let evaluate = js.mod_evaluate(id);
    js.with_event_loop_promise(evaluate, PollEventLoopOptions::default())
        .await
        .map_err(engine_error)
}

fn take_report(js: &deno_core::JsRuntime) -> Result<String, Error> {
    let state = js.op_state();
    let mut state = state.borrow_mut();
    let runtime = state.borrow_mut::<RuntimeState>();
    runtime
        .test
        .report
        .take()
        .ok_or_else(|| Error::Engine("the test harness finished without a report".to_string()))
}

fn read_test_source(root: &Path, assets: crate::Assets, url: &str) -> Result<String, Error> {
    let path = file_url_to_path(url)
        .ok_or_else(|| Error::Engine(format!("test entry is not a file URL: {url}")))?;
    if let Some(bytes) = assets.get_bytes(root, &path) {
        return String::from_utf8(bytes.to_vec())
            .map_err(|_| Error::Engine(format!("{} is not UTF-8", path.display())));
    }
    std::fs::read_to_string(&path)
        .map_err(|error| Error::Engine(format!("cannot read {}: {error}", path.display())))
}

fn engine_error(error: impl std::fmt::Display) -> Error {
    Error::Engine(error.to_string())
}
