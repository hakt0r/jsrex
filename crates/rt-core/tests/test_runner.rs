#![cfg(feature = "engine-core")]

use std::path::PathBuf;

use rt_core::{Runtime, TestSettings};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn fixture(name: &str) -> PathBuf {
    repo_root()
        .join("js")
        .join("test")
        .join("fixtures")
        .join("runner")
        .join(name)
}

fn run(name: &str) -> String {
    let mut runtime = Runtime::new(repo_root());
    runtime
        .run_tests(&fixture(name).to_string_lossy(), TestSettings::default())
        .unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn assert_passed(name: &str) {
    let report = run(name);
    assert!(report.contains("\"failed\":0"), "{name} failed:\n{report}");
}

#[test]
fn suite_lifecycle_and_modifiers() {
    assert_passed("basic.test.js");
}

#[test]
fn jsx_test_files_and_factories_are_transformed() {
    assert_passed("jsx.test.jsx");
}

#[cfg(unix)]
#[test]
fn mocks_a_bare_specifier_through_the_import_map() {
    let repo = repo_root();
    let dir = std::env::temp_dir().join(format!("jsrex-test-runner-bare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    std::os::unix::fs::symlink(repo.join("js"), dir.join("js")).unwrap();
    std::os::unix::fs::symlink(repo.join("vendor"), dir.join("vendor")).unwrap();
    std::fs::write(
        dir.join("importmap.json"),
        r#"{"imports":{"widget":"./lib/widget.js"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("lib/widget.js"), "export const value = 'real';\n").unwrap();
    let entry = dir.join("widget.test.js");
    std::fs::write(
        &entry,
        concat!(
            "import { test, expect, mock } from 'test:runner'\n",
            "import { value } from 'widget'\n",
            "mock.module('widget', () => ({ value: 'mocked' }))\n",
            "test('uses the fake package', () => { expect(value).toBe('mocked') })\n",
        ),
    )
    .unwrap();

    let mut runtime = Runtime::new(&dir);
    let report = runtime
        .run_tests(&entry.to_string_lossy(), TestSettings::default())
        .expect("bare mock runs");
    assert!(report.contains("\"failed\":0"), "{report}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mock_module_replaces_static_imports() {
    assert_passed("mock.test.js");
}

#[test]
fn import_original_keeps_untouched_exports() {
    assert_passed("partial.test.js");
}

#[test]
fn circular_imports_accept_a_mock() {
    assert_passed("circular.test.js");
}

#[test]
fn snapshot_matches_are_stable() {
    assert_passed("snapshot.test.js");
}

#[test]
fn test_files_do_not_share_mocks_or_globals() {
    assert_passed("isolation_a.test.js");
    assert_passed("isolation_b.test.js");
}

#[test]
fn failures_carry_a_visual_diff() {
    let report = run("failing.fixture.js");
    assert!(report.contains("\"failed\":2"), "{report}");
    assert!(report.contains("fails with a readable diff"), "{report}");
    assert!(report.contains("- Expected"), "{report}");
    assert!(report.contains("+ Received"), "{report}");
}
