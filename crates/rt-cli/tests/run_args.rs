//! End-to-end test for `jsrex run <entry> [args...]`: the trailing arguments
//! reach the script through `rt:os`'s `args()`.

use std::path::PathBuf;
use std::process::Command;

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
