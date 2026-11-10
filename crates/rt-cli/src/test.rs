//! `jsrex test` — discovery, an isolated worker process per file, and the
//! parent-side scheduler.
//!
//! Isolation is a hard requirement: every file runs in a fresh `jsrex` process,
//! so a module cache entry, a `mock.module` registration, or a mutated global can
//! never cross a file boundary. Parallelism is therefore process-level and the
//! default; `--serial` is the only way to ask for one-at-a-time execution.

mod config;
mod discover;
mod modules;
mod render;
mod schedule;
mod size;
mod sources;
mod worker;

pub(crate) use worker::run_worker;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rt_core::TestSize;
use serde_json::Value;

use crate::registry::parse::Parsed;

/// The hidden argv marker that turns this binary into a single-file worker.
pub(crate) const WORKER_COMMAND: &str = "__jsrex-test-worker";
/// The one-line stdout protocol between a worker and its parent.
const MARKER: &str = "__JSREX_TEST_REPORT__";
/// Base of the parent's watchdog: a worker alive past it is killed.
const WORKER_GRACE: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(20);

/// A parsed `jsrex test` invocation.
pub struct Args {
    paths: Vec<String>,
    serial: bool,
    jobs: Option<usize>,
    bail: bool,
    update: bool,
    json: bool,
    timings: bool,
    all_modules: bool,
    filter: Option<String>,
    below: Option<TestSize>,
    reporter: render::Reporter,
    timeout: Option<u64>,
}

impl Args {
    pub(crate) fn from_parsed(parsed: Parsed) -> Result<Self, String> {
        let jobs = match parsed
            .value("jobs")
            .map(|value| value.parse::<usize>())
            .transpose()
        {
            Ok(jobs) => jobs,
            Err(_) => return Err("`--jobs` needs a positive number".to_string()),
        };
        if jobs == Some(0) {
            return Err("`--jobs` needs a positive number".to_string());
        }
        let timeout = match parsed
            .value("timeout")
            .map(|value| value.parse::<u64>())
            .transpose()
        {
            Ok(timeout) => timeout,
            Err(_) => return Err("`--timeout` needs milliseconds".to_string()),
        };
        let below = match parsed.value("below") {
            Some(value) => Some(TestSize::parse(value).ok_or_else(|| {
                format!(
                    "unknown test size `{value}` (expected {})",
                    rt_core::SIZE_NAMES.join(", ")
                )
            })?),
            None => None,
        };
        let reporter = match parsed.value("reporter") {
            Some(value) => render::Reporter::parse(value).ok_or_else(|| {
                format!("unknown reporter `{value}` (expected default, dot, verbose)")
            })?,
            None => render::Reporter::Default,
        };
        Ok(Self {
            paths: parsed.positionals.clone(),
            serial: parsed.boolean("serial"),
            jobs,
            bail: parsed.boolean("bail"),
            update: parsed.boolean("update"),
            json: parsed.boolean("json"),
            timings: parsed.boolean("timings"),
            all_modules: parsed.boolean("all-modules"),
            filter: parsed.value("filter").map(str::to_string),
            below,
            reporter,
            timeout,
        })
    }

    fn jobs(&self) -> usize {
        if self.serial {
            return 1;
        }
        self.jobs
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |count| count.get()))
    }
}

/// Run the suite and print the report. Returns `Err` when any test failed, so
/// the process exits non-zero.
pub(crate) fn run(args: &Args) -> Result<(), String> {
    let files = discover::discover(&args.paths)?;
    if files.is_empty() {
        return Err("no test files found (expected *.test.js or *.spec.js)".to_string());
    }
    let started = Instant::now();
    let progress = Mutex::new(render::Progress::new(args.reporter, args.json));
    let outcomes = schedule::run_files(&files, args, &progress);
    let summary = match args.json {
        true => render::json(&files, &outcomes, started.elapsed()),
        false => {
            let mut progress = progress
                .into_inner()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            progress.finish();
            let summary = render::report(&files, &outcomes, args.reporter, started.elapsed());
            if args.timings {
                render::timings(&outcomes);
            }
            summary
        }
    };
    if summary.failed == 0 {
        return Ok(());
    }
    Err(format!(
        "{} test file(s) failed ({} test(s) failed)",
        summary.failed_files, summary.failed
    ))
}

/// One file's result: its JSON report when the worker got that far, plus stderr.
#[derive(Clone)]
pub(crate) struct FileOutcome {
    pub(crate) file: PathBuf,
    pub(crate) report: Option<Value>,
    pub(crate) stderr: String,
    pub(crate) failure: Option<String>,
    pub(crate) elapsed: Duration,
}

impl FileOutcome {
    fn passed(&self) -> bool {
        let Some(report) = &self.report else {
            return false;
        };
        render::failed_tests(report) == 0 && self.failure.is_none()
    }
}

fn run_child(file: &Path, index: usize, plans: &modules::Plans, args: &Args) -> FileOutcome {
    let started = Instant::now();
    let config = match config::load(file) {
        Ok(config) => config,
        Err(message) => return unstarted(file, message),
    };
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => return unstarted(file, format!("cannot locate the jsrex binary: {error}")),
    };
    let mut command = Command::new(exe);
    command
        .arg(WORKER_COMMAND)
        .arg(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .envs(config.env);
    if let Some(dir) = plans.env(index) {
        command.env("JSREX_MODULES", dir);
    }
    if let Some(timeout) = args.timeout {
        command.arg("--timeout").arg(timeout.to_string());
    }
    if args.bail {
        command.arg("--bail");
    }
    if args.update {
        command.arg("--update");
    }
    if let Some(filter) = &args.filter {
        command.arg("--filter").arg(filter);
    }
    if let Some(below) = args.below {
        command.arg("--below").arg(below.as_str());
    }
    let limit = deadline(file, args);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return unstarted(file, format!("cannot start test worker: {error}")),
    };
    let stdout = child.stdout.take().map(collect);
    let stderr = child.stderr.take().map(collect);
    let status = wait_with_deadline(&mut child, limit);
    let stdout = stdout
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let report = stdout
        .lines()
        .find_map(|line| line.strip_prefix(MARKER))
        .and_then(|json| serde_json::from_str(json).ok());
    let failure = (report.is_none() || status.is_none()).then(|| match status {
        Some(status) => format!("worker exited without a report (status {status:?})\n{stderr}"),
        None => format!(
            "worker did not finish within {}s and was killed\n{stderr}",
            limit.as_secs()
        ),
    });
    FileOutcome {
        file: file.to_path_buf(),
        report,
        stderr,
        failure,
        elapsed: started.elapsed(),
    }
}

fn unstarted(file: &Path, failure: String) -> FileOutcome {
    FileOutcome {
        file: file.to_path_buf(),
        report: None,
        stderr: String::new(),
        failure: Some(failure),
        elapsed: Duration::ZERO,
    }
}

/// How long a single worker may live. The worker's own per-test timeouts mean a
/// healthy file finishes well inside this; the parent needs a bound of its own
/// because a stalled runtime op can leave the child alive after its tests.
fn deadline(file: &Path, args: &Args) -> Duration {
    let slots = size::scan(file).capped(args.below).slots();
    WORKER_GRACE + Duration::from_secs(slots as u64 * 2)
}

fn collect<R: std::io::Read + Send + 'static>(mut pipe: R) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::Read::read_to_end(&mut pipe, &mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// `None` means the worker had to be killed.
fn wait_with_deadline(child: &mut std::process::Child, limit: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_past_its_deadline_is_killed() {
        let mut child = Command::new("sleep")
            .arg("5")
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let started = Instant::now();
        assert!(wait_with_deadline(&mut child, Duration::from_millis(100)).is_none());
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(child.try_wait().expect("reaped").is_some());
    }

    #[test]
    fn a_quick_worker_exits_normally() {
        let mut child = Command::new("true").spawn().expect("spawn true");
        let status = wait_with_deadline(&mut child, Duration::from_secs(5));
        assert!(status.is_some());
    }

    #[test]
    fn defaults_to_all_cores_but_serial_wins() {
        let args = Args {
            paths: Vec::new(),
            serial: false,
            jobs: None,
            bail: false,
            update: false,
            json: false,
            timings: false,
            all_modules: false,
            filter: None,
            below: None,
            reporter: render::Reporter::Default,
            timeout: None,
        };
        assert!(args.jobs() >= 1);
        assert_eq!(
            Args {
                serial: true,
                jobs: Some(8),
                ..args
            }
            .jobs(),
            1
        );
    }
}
