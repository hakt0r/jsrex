//! The summary tail: slow and hung call-outs, then the totals block.
//!
//! This is not a reporter. Every reporter ends with the same summary, so the
//! numbers and the warnings are in one predictable place.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::test::FileOutcome;

use super::{count, display, duration, file_failed, tests, Paint, Summary};

pub(super) struct SlowTest {
    name: String,
    duration: f64,
    budget: u64,
    size: String,
}

#[derive(Default)]
pub(super) struct Totals {
    pub(super) passed: usize,
    pub(super) failed: usize,
    pub(super) skipped: usize,
    pub(super) todo: usize,
    pub(super) slow: Vec<SlowTest>,
    pub(super) hangs: usize,
    passed_files: usize,
    pub(super) failed_files: usize,
    files: usize,
}

impl Totals {
    pub(super) fn collect(files: &[PathBuf], outcomes: &[Option<FileOutcome>]) -> Self {
        let mut totals = Self::default();
        for (index, outcome) in outcomes.iter().enumerate() {
            let Some(outcome) = outcome else { continue };
            let file = files.get(index).unwrap_or(&outcome.file);
            match &outcome.report {
                Some(report) => {
                    totals.files += 1;
                    totals.passed += count(report, "passed");
                    totals.failed += count(report, "failed");
                    totals.skipped += count(report, "skipped");
                    totals.todo += count(report, "todo");
                    totals.absorb(file, report);
                }
                None => totals.failed += 1,
            }
            if file_failed(outcome) {
                totals.failed_files += 1;
            } else {
                totals.passed_files += 1;
            }
        }
        totals
    }

    fn absorb(&mut self, file: &Path, report: &Value) {
        let file = display(file);
        for test in tests(report) {
            if test.get("timedOut").and_then(Value::as_bool) == Some(true) {
                self.hangs += 1;
            }
            if test.get("slow").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            self.slow.push(SlowTest {
                name: format!(
                    "{file} > {}",
                    test.get("name").and_then(Value::as_str).unwrap_or_default()
                ),
                duration: test.get("duration").and_then(Value::as_f64).unwrap_or(0.0),
                budget: test.get("budget").and_then(Value::as_u64).unwrap_or(0),
                size: test
                    .get("size")
                    .and_then(Value::as_str)
                    .unwrap_or("xxs")
                    .to_string(),
            });
        }
    }

    pub(super) fn summary(&self) -> Summary {
        Summary {
            failed: self.failed,
            failed_files: self.failed_files,
        }
    }
}

pub(super) fn print_slow(paint: &Paint, totals: &Totals) {
    if totals.slow.is_empty() {
        return;
    }
    println!();
    println!(
        "{} {}",
        paint.bold("Slow tests "),
        paint.yellow(&format!("{} over the size budget", totals.slow.len()))
    );
    for slow in &totals.slow {
        let budget = format!("{} budget {}", slow.size, duration(slow.budget as f64));
        println!(
            "  {} {}  {}  {}",
            paint.yellow("!"),
            paint.yellow(&duration(slow.duration)),
            paint.dim(&format!("({budget})")),
            slow.name
        );
    }
}

pub(super) fn print_totals(paint: &Paint, totals: &Totals, elapsed: Duration) {
    println!();
    let file_status = format!(
        "{} passed, {} failed, {} total",
        totals.passed_files, totals.failed_files, totals.files
    );
    let test_status = format!(
        "{} passed, {} failed, {} skipped, {} todo",
        totals.passed, totals.failed, totals.skipped, totals.todo
    );
    let file_line = match totals.failed_files {
        0 => paint.green(&file_status),
        _ => paint.red(&file_status),
    };
    let test_line = match totals.failed {
        0 => paint.green(&test_status),
        _ => paint.red(&test_status),
    };
    println!("{}  {}", paint.bold("Test Files "), file_line);
    println!("{}  {}", paint.bold("Tests      "), test_line);
    if !totals.slow.is_empty() {
        println!(
            "{}  {}",
            paint.bold("Slow       "),
            paint.yellow(&format!("{} over budget", totals.slow.len()))
        );
    }
    if totals.hangs > 0 {
        println!(
            "{}  {}",
            paint.bold("Hangs      "),
            paint.red(&format!("{} timed out", totals.hangs))
        );
    }
    println!(
        "{}  {}",
        paint.bold("Duration   "),
        paint.dim(&duration(elapsed.as_secs_f64() * 1000.0))
    );
}
