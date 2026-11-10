//! The worker side of `jsrex test`: one file, one process.
//!
//! The worker speaks one line to its parent — the report marker followed by
//! JSON — so the parent never parses test output and parallel workers cannot
//! interleave.

use std::path::Path;

use rt_core::{TestSettings, TestSize};
use serde_json::Value;

use crate::{build_runtime, entry_import_map, resolve_root};

use super::MARKER;

/// Execute one test file in this process and print its report marker.
pub(crate) fn run_worker(args: &[String]) -> Result<(), String> {
    let mut file = None;
    let mut settings = TestSettings::default();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--bail" => settings.bail = true,
            "--update" => settings.update_snapshots = true,
            "--timeout" => {
                index += 1;
                settings.timeout_ms = Some(
                    args.get(index)
                        .and_then(|value| value.parse().ok())
                        .ok_or_else(|| "`--timeout` needs milliseconds".to_string())?,
                );
            }
            "--filter" => {
                index += 1;
                settings.filter = args.get(index).cloned();
            }
            "--below" => {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| "`--below` needs a size".to_string())?;
                settings.below = Some(
                    TestSize::parse(value).ok_or_else(|| format!("unknown test size `{value}`"))?,
                );
            }
            value => {
                if value.starts_with("--") {
                    return Err(format!("unknown worker flag `{value}`"));
                }
                file = Some(value.to_string());
            }
        }
        index += 1;
    }
    let file = file.ok_or_else(|| "the test worker needs a file".to_string())?;
    let report = match execute(&file, settings) {
        Ok(report) => report,
        Err(error) => error_report(&file, &error),
    };
    println!("{MARKER}{}", report.to_string());
    Ok(())
}

fn execute(file: &str, settings: TestSettings) -> Result<Value, String> {
    let (root, assets) = resolve_root()?;
    let import_map = entry_import_map(Path::new(file))?;
    let mut runtime = build_runtime(&root, assets, None, import_map)?;
    let path =
        std::fs::canonicalize(file).map_err(|error| format!("cannot resolve `{file}`: {error}"))?;
    let json = runtime
        .run_tests(&path.to_string_lossy(), settings)
        .map_err(|error| error.to_string())?;
    serde_json::from_str(&json).map_err(|error| format!("invalid worker report: {error}"))
}

fn error_report(file: &str, error: &str) -> Value {
    serde_json::json!({
        "file": file,
        "duration": 0,
        "counts": { "passed": 0, "failed": 1, "skipped": 0, "todo": 0 },
        "tests": [{
            "name": "<load>",
            "status": "failed",
            "duration": 0,
            "logs": [],
            "error": { "name": "Error", "message": error, "stack": error },
        }],
    })
}
