//! Shared harness plumbing: free ports, unique state dirs, row outcomes.

use std::collections::HashSet;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub type Check<T = ()> = Result<T, String>;

pub fn check(condition: bool, message: impl Into<String>) -> Check<()> {
    if condition {
        Ok(())
    } else {
        Err(message.into())
    }
}

/// A port in the range the kernel does not hand out for outbound connects,
/// taken from a per-process block so concurrent test binaries cannot collide.
///
/// A bare bind-to-zero is wrong here for three reasons: the OS can hand two
/// helpers the same just-released port, an ephemeral port (`32768`+) can be
/// squatted by an unrelated socket's local address before the server binds it,
/// and another test binary probing the same range can pick the same port between
/// its probe and its bind. The issued set, the sub-ephemeral range and the
/// process block each remove one of those.
pub fn free_port() -> u16 {
    static ISSUED: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    const BLOCKS: u32 = 100;
    const WIDTH: u32 = 120;
    const BASE: u32 = 20_000;
    let issued = ISSUED.get_or_init(|| Mutex::new(HashSet::new()));
    let mut issued = issued.lock().expect("issued port set");
    let block = u64::from(BASE + (std::process::id() % BLOCKS) * WIDTH);
    for _ in 0..WIDTH {
        let port = (block + NEXT.fetch_add(1, Ordering::Relaxed) % u64::from(WIDTH)) as u16;
        if issued.contains(&port) {
            continue;
        }
        if TcpListener::bind(("127.0.0.1", port)).is_err() {
            continue;
        }
        issued.insert(port);
        return port;
    }
    panic!("no free port left in this process's block at {block}");
}

pub fn unique_dir(tag: &str) -> PathBuf {
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "jsrex-matrix-{}-{nanos}-{count}-{tag}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create matrix state dir");
    dir
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Fail,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
        }
    }
}

pub struct Outcome {
    pub status: Status,
    pub notes: String,
}

impl Outcome {
    pub fn pass(notes: impl Into<String>) -> Self {
        Self {
            status: Status::Pass,
            notes: notes.into(),
        }
    }

    pub fn fail(notes: impl Into<String>) -> Self {
        Self {
            status: Status::Fail,
            notes: notes.into(),
        }
    }
}
