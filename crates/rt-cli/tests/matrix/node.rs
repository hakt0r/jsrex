//! The `jsrex` process guard plus the harness's node-facing HTTP helpers.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::http;
use crate::support::{check, unique_dir, Check};

pub const TOKEN: &str = "matrix-token";
pub const TTL_SHORT: u32 = 800;
pub const TTL_LONG: u32 = 10_000;

const CELL_CLASS: &str = "matrix";
const CELL_ID: &str = "one";

pub struct Node {
    pub port: u16,
    name: String,
    role: String,
    dir: PathBuf,
    owns_dir: bool,
    child: Option<Child>,
}

impl Node {
    pub fn spawn(name: &str, role: &str, port: u16, peer: Option<u16>, ttl_ms: u32) -> Check<Self> {
        let dir = unique_dir(name);
        Self::launch(dir, name, role, port, peer.as_slice(), ttl_ms, &[])
    }

    pub fn spawn_sql(
        name: &str,
        role: &str,
        port: u16,
        peer: Option<u16>,
        ttl_ms: u32,
    ) -> Check<Self> {
        let dir = unique_dir(name);
        Self::launch(
            dir,
            name,
            role,
            port,
            peer.as_slice(),
            ttl_ms,
            &[("ENGINE", "sql")],
        )
    }

    pub fn spawn_many(
        name: &str,
        role: &str,
        port: u16,
        peers: &[u16],
        ttl_ms: u32,
    ) -> Check<Self> {
        let dir = unique_dir(name);
        Self::launch(dir, name, role, port, peers, ttl_ms, &[])
    }

    pub fn spawn_sql_many(
        name: &str,
        role: &str,
        port: u16,
        peers: &[u16],
        ttl_ms: u32,
    ) -> Check<Self> {
        let dir = unique_dir(name);
        Self::launch(dir, name, role, port, peers, ttl_ms, &[("ENGINE", "sql")])
    }

    pub fn spawn_at(
        dir: PathBuf,
        name: &str,
        role: &str,
        port: u16,
        peer: Option<u16>,
        ttl_ms: u32,
    ) -> Check<Self> {
        let mut node = Self::launch(dir, name, role, port, peer.as_slice(), ttl_ms, &[])?;
        node.owns_dir = false;
        Ok(node)
    }

    pub fn pause(&mut self) {
        if let Some(pid) = self.pid() {
            signal(pid, libc::SIGSTOP);
        }
    }

    pub fn resume(&mut self) {
        if let Some(pid) = self.pid() {
            signal(pid, libc::SIGCONT);
        }
    }

    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    fn launch(
        dir: PathBuf,
        name: &str,
        role: &str,
        port: u16,
        peers: &[u16],
        ttl: u32,
        extra: &[(&str, &str)],
    ) -> Check<Self> {
        let stdout = create_log(&dir, "stdout", name)?;
        let stderr = create_log(&dir, "stderr", name)?;
        let mut command = base_command(&dir, name, role, port, ttl, stdout, stderr);
        if let Some(&first) = peers.first() {
            command.env("PEER_URL", peer_url(first));
            command.env("PEER_URLS", peer_urls(peers));
        }
        for (key, value) in extra {
            command.env(key, value);
        }
        let child = command
            .spawn()
            .map_err(|error| format!("node {name}: spawn: {error}"))?;
        Ok(Self {
            port,
            name: name.to_string(),
            role: role.to_string(),
            dir,
            owns_dir: true,
            child: Some(child),
        })
    }

    pub fn wait_up(&mut self, deadline: Instant) -> Check<()> {
        let mut last = String::from("no attempt");
        while Instant::now() < deadline {
            if let Some(status) = self.exit_status() {
                return Err(format!(
                    "node {} exited with {status} before listening\n{}",
                    self.name,
                    self.logs()
                ));
            }
            match http::get(self.port, "/health", Duration::from_millis(500)) {
                Ok(reply)
                    if reply.status == 200
                        && (self.role != "owner" || reply.body.contains("\"mine\":true")) =>
                {
                    return Ok(())
                }
                Ok(reply) if reply.status == 200 => {
                    last = String::from("listening, lease not acquired")
                }
                Ok(reply) => last = format!("status {}", reply.status),
                Err(error) => last = error.to_string(),
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        Err(format!(
            "node {} never answered /health on port {} ({last})\n{}",
            self.name,
            self.port,
            self.logs()
        ))
    }

    pub fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn exit_status(&mut self) -> Option<std::process::ExitStatus> {
        let child = self.child.as_mut()?;
        match child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => None,
        }
    }

    fn logs(&self) -> String {
        let read = |kind: &str| {
            let path = self.dir.join(format!("{kind}-{}.log", self.name));
            for _ in 0..20 {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if !text.is_empty() {
                        return text;
                    }
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            std::fs::read_to_string(&path).unwrap_or_default()
        };
        format!(
            "--- node {} stdout ---\n{}\n--- stderr ---\n{}",
            self.name,
            read("stdout"),
            read("stderr")
        )
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.kill();
        if self.owns_dir {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub struct Health {
    pub seq: u64,
    pub cv: u64,
    pub epoch: u64,
    pub owner: Option<String>,
    pub quarantined: Option<u64>,
}

pub struct State {
    pub seq: u64,
    pub cv: u64,
    pub epoch: u64,
}

pub fn health(port: u16) -> Check<Health> {
    let reply = http::get(port, "/health", Duration::from_millis(700))
        .map_err(|error| format!("health on {port}: {error}"))?;
    check(
        reply.status == 200,
        format!("health on {port}: status {}", reply.status),
    )?;
    Ok(Health {
        seq: http::number(&reply.body, "seq").unwrap_or(0),
        cv: http::number(&reply.body, "cv").unwrap_or(0),
        epoch: http::number(&reply.body, "epoch").unwrap_or(0),
        owner: http::field(&reply.body, "owner"),
        quarantined: http::number(&reply.body, "quarantined"),
    })
}

pub fn state(port: u16) -> Check<State> {
    let reply = http::get(port, "/state", Duration::from_millis(700))
        .map_err(|error| format!("state on {port}: {error}"))?;
    check(
        reply.status == 200,
        format!("state on {port}: status {}", reply.status),
    )?;
    Ok(State {
        seq: http::number(&reply.body, "seq").unwrap_or(0),
        cv: http::number(&reply.body, "cv").unwrap_or(0),
        epoch: http::number(&reply.body, "epoch").unwrap_or(0),
    })
}

pub fn read_value(port: u16, key: &str) -> Check<Option<String>> {
    let path = format!("/read?key={key}");
    let reply = http::get(port, &path, Duration::from_millis(700))
        .map_err(|error| format!("read {key} on {port}: {error}"))?;
    check(
        reply.status == 200,
        format!("read {key} on {port}: status {}", reply.status),
    )?;
    Ok(http::field(&reply.body, "value"))
}

pub fn write_key(port: u16, key: &str, value: &str, timeout: Duration) -> io::Result<http::Reply> {
    write_key_peer(port, key, value, true, timeout)
}

pub fn write_key_peer(
    port: u16,
    key: &str,
    value: &str,
    peer: bool,
    timeout: Duration,
) -> io::Result<http::Reply> {
    let suffix = if peer { "" } else { "&peer=0" };
    http::post(
        port,
        &format!("/write?key={key}&value={value}{suffix}"),
        &[],
        timeout,
    )
}

pub fn snapshot(port: u16, timeout: Duration) -> io::Result<http::Reply> {
    http::post(port, "/snapshot", &[], timeout)
}

pub fn promote(port: u16, timeout: Duration) -> io::Result<http::Reply> {
    http::post(port, "/promote", &[], timeout)
}

pub fn resync(port: u16, timeout: Duration) -> io::Result<http::Reply> {
    http::post(port, "/resync", &[], timeout)
}

pub fn schema(port: u16) -> Check<u64> {
    let reply = http::get(port, "/schema", Duration::from_millis(700))
        .map_err(|error| format!("schema on {port}: {error}"))?;
    check(
        reply.status == 200,
        format!("schema on {port}: status {}", reply.status),
    )?;
    Ok(http::number(&reply.body, "version").unwrap_or(0))
}

pub fn wait_value(port: u16, key: &str, expected: &str, deadline: Instant) -> Check<()> {
    let mut last = String::from("no attempt");
    while Instant::now() < deadline {
        match read_value(port, key) {
            Ok(Some(value)) if value == expected => return Ok(()),
            Ok(Some(value)) => last = format!("{value:?}"),
            Ok(None) => last = String::from("missing"),
            Err(error) => last = error,
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(format!(
        "port {port}: key {key} never became {expected:?} ({last})"
    ))
}

pub fn wait_seq_equal(left: u16, right: u16, deadline: Instant) -> Check<(u64, u64)> {
    let mut last = String::new();
    while Instant::now() < deadline {
        let left_health = health(left);
        let right_health = health(right);
        match (left_health, right_health) {
            (Ok(a), Ok(b)) if a.seq == b.seq && a.cv == b.cv => return Ok((a.seq, a.cv)),
            (Ok(a), Ok(b)) => last = format!("seq {}/{} cv {}/{}", a.seq, b.seq, a.cv, b.cv),
            (Err(error), _) | (_, Err(error)) => last = error,
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(format!(
        "ports {left}/{right}: seq never converged ({last})"
    ))
}

pub fn promote_until(port: u16, deadline: Instant) -> Check<u64> {
    let mut last = String::from("no attempt");
    while Instant::now() < deadline {
        match promote(port, Duration::from_millis(900)) {
            Ok(reply) if reply.status == 200 => {
                return Ok(http::number(&reply.body, "epoch").unwrap_or(0))
            }
            Ok(reply) => last = format!("status {} {}", reply.status, reply.body),
            Err(error) => last = error.to_string(),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("port {port}: promote never succeeded ({last})"))
}

fn peer_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

fn peer_urls(peers: &[u16]) -> String {
    peers
        .iter()
        .map(|&port| peer_url(port))
        .collect::<Vec<_>>()
        .join(",")
}

fn create_log(dir: &Path, kind: &str, name: &str) -> Check<std::fs::File> {
    let path = dir.join(format!("{kind}-{name}.log"));
    std::fs::File::create(&path).map_err(|error| format!("node {name}: {kind} log: {error}"))
}

fn base_command(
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

fn signal(pid: u32, signal: libc::c_int) {
    // SAFETY: `kill(2)` on a plain process id; a stale pid simply returns ESRCH.
    let _ = unsafe { libc::kill(pid as i32, signal) };
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("matrix")
        .join("node.js")
}
