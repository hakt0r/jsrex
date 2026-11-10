//! `--timings`: every file's wall time, slowest first.
//!
//! Wall time minus the suite's own duration is what the worker spent before and
//! after the tests — module loading and runtime construction — so the two
//! columns say where a slow file's time went.

use std::time::Duration;

use serde_json::Value;

use super::{display, duration, Paint};
use crate::test::FileOutcome;

pub(super) fn print(outcomes: &[Option<FileOutcome>]) {
    let paint = Paint::new();
    let mut rows: Vec<(&FileOutcome, Duration)> = outcomes
        .iter()
        .flatten()
        .map(|outcome| (outcome, outcome.elapsed))
        .collect();
    rows.sort_by(|left, right| right.1.cmp(&left.1));
    println!();
    println!("{}", paint.bold("File timings"));
    for (outcome, elapsed) in rows {
        print_row(&paint, outcome, elapsed);
    }
}

fn print_row(paint: &Paint, outcome: &FileOutcome, elapsed: Duration) {
    let suites = suite_ms(outcome.report.as_ref());
    let wall = elapsed.as_secs_f64() * 1000.0;
    let detail = format!(
        "setup {} tests {}",
        duration((wall - suites).max(0.0)),
        duration(suites)
    );
    println!(
        "  {}  {}  {}",
        duration(wall),
        paint.dim(&detail),
        display(&outcome.file)
    );
}

fn suite_ms(report: Option<&Value>) -> f64 {
    report
        .and_then(|report| report.get("duration"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}
