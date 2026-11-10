//! `op_test_*` — the native side of the test runner.
//!
//! These ops are deliberately small: module mocking is enforced by the loader,
//! not by a JS shim, and results travel as one JSON string. The snapshot op is
//! the only one that touches the disk.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use deno_core::{op2, OpState};

use crate::loader::file_url_to_path;

use super::super::test_support::ORIGINAL_QUERY;
use super::super::RuntimeState;

/// `op_test_mock_register` — the URL is mocked and exposes exactly `names`.
#[op2]
pub(crate) fn op_test_mock_register(
    state: &mut OpState,
    #[string] url: String,
    #[serde] names: Vec<String>,
) {
    let runtime = state.borrow_mut::<RuntimeState>();
    runtime.test.mocks.borrow_mut().insert(url, names);
}

/// `op_test_mock_origin` — the real module's URL behind a mocked one, for
/// `importOriginal()`. The loader's original-query bypass keeps it unmocked.
#[op2]
#[string]
pub(crate) fn op_test_mock_origin(#[string] url: String) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{ORIGINAL_QUERY}")
}

/// `op_test_resolve` — resolve a mock specifier exactly as the loader would.
#[op2]
#[string]
pub(crate) fn op_test_resolve(
    state: &mut OpState,
    #[string] specifier: String,
    #[string] base: String,
) -> Result<String, io::Error> {
    let runtime = state.borrow_mut::<RuntimeState>();
    runtime
        .test
        .resolve(&specifier, &base)
        .map_err(|error| io::Error::new(io::ErrorKind::NotFound, error.to_string()))
}

/// `op_test_report` — the harness hands over its finished JSON report.
#[op2(fast)]
pub(crate) fn op_test_report(state: &mut OpState, #[string] report: String) {
    let runtime = state.borrow_mut::<RuntimeState>();
    runtime.test.report = Some(report);
}

/// The answer to a snapshot comparison.
#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct SnapshotResult {
    pub(crate) status: &'static str,
    pub(crate) expected: String,
}

/// `op_test_snapshot` — read/compare/write `<test>.snap` for one key.
#[op2]
#[serde]
pub(crate) fn op_test_snapshot(
    state: &mut OpState,
    #[string] key: String,
    #[string] value: String,
) -> Result<SnapshotResult, io::Error> {
    let runtime = state.borrow_mut::<RuntimeState>();
    let file = runtime
        .test
        .file
        .clone()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no test file is active"))?;
    let path = snapshot_path(&file)?;
    let mut snapshots = read_snapshots(&path)?;
    let update = runtime.test.settings.update_snapshots;
    if update || !snapshots.contains_key(&key) {
        snapshots.insert(key, value.clone());
        write_snapshots(&path, &snapshots)?;
        return Ok(SnapshotResult {
            status: "written",
            expected: value,
        });
    }
    let expected = snapshots.get(&key).cloned().unwrap_or_default();
    let status = if expected == value {
        "matched"
    } else {
        "mismatch"
    };
    Ok(SnapshotResult { status, expected })
}

fn snapshot_path(url: &str) -> Result<PathBuf, io::Error> {
    let path = file_url_to_path(url)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("not a file URL: {url}")))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "test file has no name"))?;
    Ok(path.with_file_name(format!("{name}.snap")))
}

fn read_snapshots(path: &PathBuf) -> Result<BTreeMap<String, String>, io::Error> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    serde_json::from_str(&text)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
}

fn write_snapshots(path: &PathBuf, snapshots: &BTreeMap<String, String>) -> Result<(), io::Error> {
    let text = serde_json::to_string_pretty(snapshots)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))?;
    let temporary = path.with_extension("snap.tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, path)
}
