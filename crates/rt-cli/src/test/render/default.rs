//! The default reporter: one line per file as it finishes, failures printed
//! underneath that file so a parallel run still reads top to bottom.

use std::path::Path;

use serde_json::Value;

use crate::test::FileOutcome;

use super::{count, display, file_failed, print_indented, size_tag, test_name, tests, Paint};

pub(super) fn file(paint: &Paint, file: &Path, outcome: &FileOutcome) {
    let report = outcome.report.as_ref();
    print_file(paint, file, report, file_failed(outcome));
    print_failures(paint, outcome);
}

fn print_file(paint: &Paint, file: &Path, report: Option<&Value>, failed: bool) {
    let name = display(file);
    if failed {
        let counts = report
            .map(|report| {
                format!(
                    "{} passed, {} failed{}",
                    count(report, "passed"),
                    count(report, "failed"),
                    size_tag(report)
                )
            })
            .unwrap_or_else(|| "no report".to_string());
        println!(
            "{} {}  {}",
            paint.red("FAIL"),
            name,
            paint.dim(&format!("({counts})"))
        );
        return;
    }
    let report = report.unwrap_or(&Value::Null);
    println!(
        "{} {}  {}",
        paint.green("PASS"),
        name,
        paint.dim(&format!(
            "({} tests{})",
            count(report, "passed"),
            size_tag(report)
        ))
    );
}

/// Everything that explains a failing file: the load error, the worker's stderr
/// and one block per failing test.
pub(super) fn print_failures(paint: &Paint, outcome: &FileOutcome) {
    if let Some(error) = &outcome.failure {
        print_indented(error, "  ");
    }
    if file_failed(outcome) && !outcome.stderr.is_empty() {
        print_indented(&outcome.stderr, "  ");
    }
    let Some(report) = &outcome.report else {
        return;
    };
    for test in tests(report) {
        if test.get("status").and_then(Value::as_str) != Some("failed") {
            continue;
        }
        print_test_failure(paint, &test);
    }
}

fn print_test_failure(paint: &Paint, test: &Value) {
    let marker = match test.get("timedOut").and_then(Value::as_bool) {
        Some(true) => format!("{} (timed out)", paint.red("●")),
        _ => paint.red("●"),
    };
    println!("\n  {marker} {}", paint.bold(test_name(test)));
    if let Some(error) = test.get("error") {
        if let Some(message) = error.get("message").and_then(Value::as_str) {
            print_indented(message, "    ");
        }
        if let Some(stack) = error.get("stack").and_then(Value::as_str) {
            for line in stack
                .lines()
                .filter(|line| line.trim_start().starts_with("at "))
            {
                println!("    {}", paint.dim(line.trim()));
            }
        }
    }
    if let Some(logs) = test.get("logs").and_then(Value::as_array) {
        for log in logs {
            if let Some(text) = log.as_str() {
                println!("    {}", paint.dim(text));
            }
        }
    }
}
