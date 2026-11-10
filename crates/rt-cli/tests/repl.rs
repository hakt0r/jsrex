//! The `jsrex repl` command, end to end through a child process: one persistent
//! session evaluates every line, top-level `await` works, and `.exit` ends it.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn repl_evaluates_persists_and_awaits() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(repo_root())
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn jsrex repl");

    {
        let stdin = child.stdin.as_mut().expect("stdin is piped");
        stdin
            .write_all(b"1 + 1\nconst x = 5\nx * 2\nawait Promise.resolve(42)\n.exit\n")
            .expect("write repl input");
    }

    let output = child.wait_with_output().expect("repl process exits");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "repl failed: {stderr}");

    let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
    assert!(lines.contains(&"2"), "1 + 1 did not print: {stdout}");
    assert!(
        lines.contains(&"10"),
        "declarations did not persist: {stdout}"
    );
    assert!(
        lines.contains(&"42"),
        "top-level await did not resolve: {stdout}"
    );
}
