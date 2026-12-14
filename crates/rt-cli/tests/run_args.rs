//! End-to-end tests for one-shot CLI commands: `jsrex run` argument forwarding
//! and `jsrex eval` top-level awaits.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn run_forwards_trailing_arguments_to_the_script() {
    let dir = std::env::temp_dir().join("jsrex-cli-run-args");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dir.join("argv.mjs");
    std::fs::write(
        &entry,
        "import { args } from 'rt:os'\nconsole.log(JSON.stringify(args()))\n",
    )
    .unwrap();
    let path = std::fs::canonicalize(&entry).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(repo_root())
        .arg("run")
        .arg(&path)
        .args(["alpha", "beta"])
        .output()
        .expect("run jsrex");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "run failed:\n{stdout}");
    let reported: Vec<String> =
        serde_json::from_str(stdout.trim()).expect("the script prints a JSON array");
    assert_eq!(
        reported,
        vec![
            path.to_string_lossy().into_owned(),
            "alpha".to_string(),
            "beta".to_string()
        ]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn eval_drives_a_top_level_await_against_its_own_listener() {
    let source = concat!(
        "import { serve, Response } from 'rt:std';",
        "const s = serve({ host: '127.0.0.1', port: 0 }, () => new Response('ok'));",
        "const r = await fetch('http://127.0.0.1:' + s.port + '/');",
        "console.log(await r.text());",
        "s.close();",
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(repo_root())
        .arg("eval")
        .arg(source)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn jsrex eval");

    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().expect("poll jsrex eval") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("jsrex eval did not settle its top-level await");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut stdout = String::new();
    child
        .stdout
        .take()
        .expect("piped stdout")
        .read_to_string(&mut stdout)
        .expect("read eval stdout");
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("piped stderr")
        .read_to_string(&mut stderr)
        .expect("read eval stderr");
    assert!(status.success(), "eval failed: {stderr}");
    assert_eq!(stdout.trim(), "ok");
}
