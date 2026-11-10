//! End-to-end test for `jsrex task`: scripts resolve from `./tasks`, the suffix
//! is optional, and trailing arguments reach the script through `rt:os`.

use std::process::Command;

#[test]
fn task_lists_and_runs_scripts_from_the_tasks_directory() {
    let dir = std::env::temp_dir().join("jsrex-cli-task");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tasks")).unwrap();
    let entry = dir.join("tasks/argv.mjs");
    std::fs::write(
        &entry,
        "import { args } from 'rt:os'\nconsole.log(JSON.stringify(args()))\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tasks/echo.sh"),
        "#!/bin/sh\nprintf 'shell:%s\\n' \"$*\"\n",
    )
    .unwrap();

    let listing = Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(&dir)
        .arg("task")
        .output()
        .expect("list tasks");
    let stdout = String::from_utf8_lossy(&listing.stdout);
    assert!(listing.status.success(), "list failed:\n{stdout}");
    assert!(stdout.lines().any(|line| line == "argv"), "{stdout:?}");

    let output = Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(&dir)
        .args(["task", "argv.mjs", "alpha", "beta"])
        .output()
        .expect("run task");

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "task failed:\n{stdout}");
    let reported: Vec<String> =
        serde_json::from_str(stdout.trim()).expect("the script prints a JSON array");
    assert_eq!(
        reported,
        vec![
            entry.to_string_lossy().into_owned(),
            "alpha".to_string(),
            "beta".to_string()
        ]
    );

    let output = Command::new(env!("CARGO_BIN_EXE_jsrex"))
        .current_dir(&dir)
        .args(["task", "echo", "alpha", "beta"])
        .output()
        .expect("run shell task");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "shell task failed:\n{stdout}");
    assert_eq!(stdout.trim(), "shell:alpha beta");
    std::fs::remove_dir_all(&dir).unwrap();
}
