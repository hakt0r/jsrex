//! End-to-end tests for `jsrex test`: the binary's own worker protocol,
//! parallel scheduling and process isolation.

use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn fixtures() -> PathBuf {
    repo_root().join("js/test/fixtures/runner")
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(repo_root())
        .args(args)
        .output()
        .expect("run jsrex")
}

fn json(output: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_default()
}

fn size_of(report: &serde_json::Value, name: &str) -> String {
    report["files"][0]["tests"]
        .as_array()
        .and_then(|tests| tests.iter().find(|test| test["name"] == name))
        .and_then(|test| test["size"].as_str())
        .unwrap_or_default()
        .to_string()
}

#[test]
fn parallel_files_are_isolated_and_pass() {
    let dir = fixtures();
    let output = run(&["test", dir.to_str().unwrap(), "--jobs", "4"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "test run failed:\n{stdout}");
    assert!(stdout.contains("PASS"), "{stdout}");
    assert!(
        stdout.contains("11 passed, 0 failed"),
        "expected eleven passing files:\n{stdout}"
    );
    assert!(stdout.contains("isolation_b.test.js"), "{stdout}");
}

#[test]
fn a_failure_exits_non_zero_and_prints_a_diff() {
    let failing = fixtures().join("failing.fixture.js");
    let output = run(&["test", failing.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success(),
        "expected a non-zero exit:\n{stdout}"
    );
    assert!(stdout.contains("- Expected"), "{stdout}");
    assert!(stdout.contains("+ Received"), "{stdout}");
}

#[test]
fn slow_tests_are_called_out_against_the_size_budget() {
    let slow = fixtures().join("slow.fixture.js");
    let path = slow.to_str().unwrap();

    let report = json(&run(&["test", path, "--json"]));
    assert_eq!(report["counts"]["passed"], 2);
    assert_eq!(report["counts"]["slow"], 1);
    let tests = report["files"][0]["tests"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(tests[0]["slow"], true);
    assert_eq!(tests[0]["budget"], 2_000);
    assert_eq!(tests[1]["slow"], false);
    assert_eq!(tests[1]["budget"], 30_000);

    let rendered = run(&["test", path]);
    let stdout = String::from_utf8_lossy(&rendered.stdout);
    assert!(stdout.contains("Slow tests"), "{stdout}");
    assert!(stdout.contains("1 over the size budget"), "{stdout}");
    assert!(stdout.contains("(xxs budget 2.0s)"), "{stdout}");
}

#[test]
fn a_hanging_test_is_killed_and_named() {
    let hang = fixtures().join("hang.fixture.js");
    let output = run(&["test", hang.to_str().unwrap(), "--timeout", "300"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success(),
        "a hang must fail the run:\n{stdout}"
    );
    assert!(stdout.contains("timed out after 300ms"), "{stdout}");
    assert!(stdout.contains("(timed out)"), "{stdout}");
    assert!(stdout.contains("> beforeAll"), "{stdout}");
    assert!(stdout.contains("Hangs"), "{stdout}");

    let report = json(&run(&[
        "test",
        hang.to_str().unwrap(),
        "--timeout",
        "300",
        "--json",
    ]));
    assert_eq!(report["counts"]["timedOut"], 2);
}

#[test]
fn reporters_switch_between_dots_and_per_test_lines() {
    let file = fixtures().join("basic.test.js");
    let path = file.to_str().unwrap();

    let dot = run(&["test", path, "--reporter", "dot"]);
    let dots = String::from_utf8_lossy(&dot.stdout);
    assert!(dot.status.success(), "{dots}");
    assert!(dots.trim_start().starts_with(".."), "{dots}");
    assert!(
        !dots.contains("PASS"),
        "the dot reporter prints no file lines: {dots}"
    );

    let verbose = run(&["test", path, "--reporter", "verbose"]);
    let lines = String::from_utf8_lossy(&verbose.stdout);
    assert!(verbose.status.success(), "{lines}");
    assert!(
        lines.contains("✓ User Module > runs hooks in order"),
        "{lines}"
    );
    assert!(lines.contains("○ User Module > is skipped"), "{lines}");

    let rejected = run(&["test", path, "--reporter", "bogus"]);
    assert!(!rejected.status.success(), "unknown reporters are rejected");
}

#[test]
fn serial_mode_runs_one_file_at_a_time() {
    let dir = fixtures();
    let output = run(&[
        "test",
        dir.to_str().unwrap(),
        "--serial",
        "--filter",
        "User Module",
    ]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "serial run failed:\n{stdout}");
    assert!(stdout.contains("6 passed"), "{stdout}");
}

#[test]
fn sizes_drive_scheduling_and_filtering() {
    let file = fixtures().join("sizes.test.js");
    let path = file.to_str().unwrap();

    let rendered = run(&["test", path]);
    let stdout = String::from_utf8_lossy(&rendered.stdout);
    assert!(rendered.status.success(), "sized run failed:\n{stdout}");
    assert!(stdout.contains("(4 tests, xl)"), "{stdout}");

    let report = json(&run(&["test", path, "--json"]));
    assert_eq!(report["counts"]["passed"], 4);
    assert_eq!(report["files"][0]["size"], "xl");
    assert_eq!(
        size_of(&report, "sized suite > inherits the suite size"),
        "m"
    );
    assert_eq!(size_of(&report, "small again > a tiny test"), "xs");

    let filtered = run(&["test", path, "--below", "s"]);
    let stdout = String::from_utf8_lossy(&filtered.stdout);
    assert!(filtered.status.success(), "filtered run failed:\n{stdout}");
    assert!(stdout.contains("1 passed, 0 failed, 3 skipped"), "{stdout}");
    assert!(stdout.contains("(1 tests, xs)"), "{stdout}");

    let rejected = run(&["test", path, "--below", "xxl"]);
    assert!(!rejected.status.success(), "unknown sizes are rejected");
}
