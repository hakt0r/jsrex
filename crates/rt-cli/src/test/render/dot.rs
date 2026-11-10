//! The dot reporter: one coloured character per test, printed as each file
//! finishes so the row doubles as progress.
//!
//! `.` passed, `F` failed, `s` skipped, `t` todo. A failing file breaks the row
//! and names the tests that failed; the full blocks come after the run.

use std::path::Path;

use serde_json::Value;

use crate::test::FileOutcome;

use super::{file_failed, flush, tests, Paint};

const WIDTH: usize = 78;

pub(super) struct Dots {
    columns: usize,
}

impl Dots {
    pub(super) fn new() -> Self {
        Self { columns: 0 }
    }

    pub(super) fn file(&mut self, paint: &Paint, _file: &Path, outcome: &FileOutcome) {
        let Some(report) = &outcome.report else {
            self.push(paint.red("F"));
            self.break_row();
            return;
        };
        for test in tests(report) {
            self.push(symbol(paint, &test));
        }
        if file_failed(outcome) {
            self.break_row();
        }
    }

    pub(super) fn finish(&mut self) {
        if self.columns > 0 {
            self.break_row();
        }
    }

    fn push(&mut self, symbol: String) {
        print!("{symbol}");
        flush();
        self.columns += 1;
        if self.columns >= WIDTH {
            self.break_row();
        }
    }

    fn break_row(&mut self) {
        println!();
        self.columns = 0;
    }
}

fn symbol(paint: &Paint, test: &Value) -> String {
    match test.get("status").and_then(Value::as_str) {
        Some("failed") => paint.red("F"),
        Some("skipped") => paint.yellow("s"),
        Some("todo") => paint.dim("t"),
        _ => paint.green("."),
    }
}
