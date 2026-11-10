//! Terminal rendering: live progress from a reporter, then one summary.
//!
//! The parent is the only writer, and every worker reports through
//! [`Progress`], so a parallel run still prints one clean stream. The summary is
//! deliberately not a reporter: whichever reporter is chosen, the tail of a run
//! looks the same.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::FileOutcome;

mod default;
mod dot;
mod summary;
mod timings;
mod verbose;

/// Totals the caller needs to choose an exit code.
pub(crate) struct Summary {
    pub(crate) failed: usize,
    pub(crate) failed_files: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reporter {
    Default,
    Dot,
    Verbose,
}

impl Reporter {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "default" => Some(Self::Default),
            "dot" => Some(Self::Dot),
            "verbose" => Some(Self::Verbose),
            _ => None,
        }
    }

    fn live_failures(self) -> bool {
        self == Self::Default
    }
}

/// Live output while files finish, shared by the scheduler's workers.
pub(crate) struct Progress {
    paint: Paint,
    reporter: Reporter,
    dots: dot::Dots,
    quiet: bool,
}

impl Progress {
    pub(crate) fn new(reporter: Reporter, quiet: bool) -> Self {
        Self {
            paint: Paint::new(),
            reporter,
            dots: dot::Dots::new(),
            quiet,
        }
    }

    pub(crate) fn file(&mut self, file: &Path, outcome: &FileOutcome) {
        if self.quiet {
            return;
        }
        match self.reporter {
            Reporter::Default => default::file(&self.paint, file, outcome),
            Reporter::Verbose => verbose::file(&self.paint, file, outcome),
            Reporter::Dot => self.dots.file(&self.paint, file, outcome),
        }
    }

    /// Close a dot row so the summary starts on a fresh line.
    pub(crate) fn finish(&mut self) {
        if self.quiet || self.reporter != Reporter::Dot {
            return;
        }
        self.dots.finish();
    }
}

/// Failure blocks for the reporters that do not print them as they go.
pub(crate) fn failures(outcomes: &[Option<FileOutcome>]) {
    let paint = Paint::new();
    for outcome in outcomes.iter().flatten() {
        if file_failed(outcome) {
            default::print_failures(&paint, outcome);
        }
    }
}

/// The tail of a run: slow and hung call-outs, then the totals.
pub(crate) fn summary(
    files: &[PathBuf],
    outcomes: &[Option<FileOutcome>],
    elapsed: Duration,
) -> Summary {
    let paint = Paint::new();
    let totals = summary::Totals::collect(files, outcomes);
    summary::print_slow(&paint, &totals);
    summary::print_totals(&paint, &totals, elapsed);
    totals.summary()
}

/// Per-file wall times, slowest first.
pub(crate) fn timings(outcomes: &[Option<FileOutcome>]) {
    timings::print(outcomes);
}

/// The whole report as one document; this replaces both progress and summary.
pub(crate) fn json(
    files: &[PathBuf],
    outcomes: &[Option<FileOutcome>],
    elapsed: Duration,
) -> Summary {
    let totals = summary::Totals::collect(files, outcomes);
    let reports: Vec<&Value> = outcomes
        .iter()
        .flatten()
        .filter_map(|outcome| outcome.report.as_ref())
        .collect();
    let document = serde_json::json!({
        "success": totals.failed_files == 0,
        "duration": elapsed.as_secs_f64() * 1000.0,
        "counts": {
            "passed": totals.passed,
            "failed": totals.failed,
            "skipped": totals.skipped,
            "todo": totals.todo,
            "slow": totals.slow.len(),
            "timedOut": totals.hangs,
            "files": reports.len(),
            "failedFiles": totals.failed_files,
        },
        "files": reports,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&document).unwrap_or_default()
    );
    totals.summary()
}

/// Whatever the reporter chose, a run ends with the failures that were not
/// printed live, then the summary.
pub(crate) fn report(
    files: &[PathBuf],
    outcomes: &[Option<FileOutcome>],
    reporter: Reporter,
    elapsed: Duration,
) -> Summary {
    if !reporter.live_failures() {
        failures(outcomes);
    }
    summary(files, outcomes, elapsed)
}

pub(super) fn file_failed(outcome: &FileOutcome) -> bool {
    let failed_tests = outcome.report.as_ref().map_or(0, failed_tests) > 0;
    failed_tests || outcome.failure.is_some()
}

pub(super) fn failed_tests(report: &Value) -> usize {
    count(report, "failed")
}

pub(super) fn count(report: &Value, name: &str) -> usize {
    report
        .get("counts")
        .and_then(|counts| counts.get(name))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize
}

pub(super) fn tests(report: &Value) -> Vec<Value> {
    report
        .get("tests")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn test_name(test: &Value) -> &str {
    test.get("name")
        .and_then(Value::as_str)
        .unwrap_or("<unnamed>")
}

pub(super) fn size_tag(report: &Value) -> String {
    match report.get("size").and_then(Value::as_str) {
        None | Some("xxs") => String::new(),
        Some(size) => format!(", {size}"),
    }
}

pub(super) fn duration(ms: f64) -> String {
    if ms < 1_000.0 {
        format!("{ms:.0}ms")
    } else {
        format!("{:.1}s", ms / 1000.0)
    }
}

pub(super) fn display(path: &Path) -> String {
    let Ok(cwd) = std::env::current_dir() else {
        return path.display().to_string();
    };
    path.strip_prefix(&cwd)
        .unwrap_or(path)
        .display()
        .to_string()
}

pub(super) fn print_indented(text: &str, indent: &str) {
    for line in text.lines() {
        println!("{indent}{line}");
    }
}

pub(super) fn flush() {
    let _ = std::io::stdout().flush();
}

pub(super) struct Paint {
    enabled: bool,
}

impl Paint {
    fn new() -> Self {
        let enabled = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self { enabled }
    }

    fn wrap(&self, code: &str, text: &str) -> String {
        if self.enabled {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub(super) fn green(&self, text: &str) -> String {
        self.wrap("32", text)
    }

    pub(super) fn red(&self, text: &str) -> String {
        self.wrap("31", text)
    }

    pub(super) fn yellow(&self, text: &str) -> String {
        self.wrap("33", text)
    }

    pub(super) fn dim(&self, text: &str) -> String {
        self.wrap("2", text)
    }

    pub(super) fn bold(&self, text: &str) -> String {
        self.wrap("1", text)
    }
}
