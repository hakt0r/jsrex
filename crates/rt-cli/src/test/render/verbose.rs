//! The verbose reporter: every test on its own line with duration and budget,
//! printed as each file finishes.

use std::path::Path;

use serde_json::Value;

use crate::test::FileOutcome;

use super::{count, display, duration, file_failed, size_tag, test_name, tests, Paint};

pub(super) fn file(paint: &Paint, file: &Path, outcome: &FileOutcome) {
    let failed = file_failed(outcome);
    let report = outcome.report.as_ref();
    let counts = report.map_or_else(
        || "no report".to_string(),
        |report| {
            format!(
                "{} passed, {} failed{}",
                count(report, "passed"),
                count(report, "failed"),
                size_tag(report)
            )
        },
    );
    let head = match failed {
        true => paint.red("FAIL"),
        false => paint.green("PASS"),
    };
    println!(
        "{} {}  {}",
        head,
        display(file),
        paint.dim(&format!("({counts})"))
    );
    if let Some(report) = report {
        for test in tests(report) {
            print_test(paint, &test);
        }
    }
}

fn print_test(paint: &Paint, test: &Value) {
    let mark = match test.get("status").and_then(Value::as_str) {
        Some("failed") => paint.red("✗"),
        Some("skipped") => paint.yellow("○"),
        Some("todo") => paint.dim("-"),
        _ => paint.green("✓"),
    };
    let millis = test.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let slow = match test.get("slow").and_then(Value::as_bool) {
        Some(true) => format!("  {}", paint.yellow("! over budget")),
        _ => String::new(),
    };
    println!(
        "  {mark} {}  {}{slow}",
        test_name(test),
        paint.dim(&duration(millis))
    );
}
