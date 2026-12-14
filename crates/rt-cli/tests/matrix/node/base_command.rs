use super::*;

pub(crate) fn base_command(
    dir: &Path,
    name: &str,
    role: &str,
    port: u16,
    ttl: u32,
    stdout: std::fs::File,
    stderr: std::fs::File,
) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_jsrex"));
    command
        .current_dir(repo_root())
        .arg("run")
        .arg(fixture())
        .env("JSREX_STATE_DIR", dir)
        .env("PORT", port.to_string())
        .env("ROLE", role)
        .env("OWNER", format!("node-{name}"))
        .env("TOKEN", TOKEN)
        .env("TTL", ttl.to_string())
        .env("CELL_CLASS", CELL_CLASS)
        .env("CELL_ID", CELL_ID)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    command
}


pub(crate) fn signal(pid: u32, signal: libc::c_int) {
    // SAFETY: `kill(2)` on a plain process id; a stale pid simply returns ESRCH.
    let _ = unsafe { libc::kill(pid as i32, signal) };
}


pub(crate) fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}


pub(crate) fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("matrix")
        .join("node.js")
}
