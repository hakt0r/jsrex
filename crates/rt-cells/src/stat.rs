use std::fs;
use std::io;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::cell::Cell;
use crate::id::CellId;
use crate::lease::Lease;
use crate::options::{Engine, OpenOptions};
use crate::{legacy, registry, sql, store};

const LOCK_FILE: &str = "LOCK";
const PROC: &str = "/proc";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKind {
    Kv,
    Sql,
    Unknown,
}

impl EngineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kv => "kv",
            Self::Sql => "sql",
            Self::Unknown => "unknown",
        }
    }

    fn from_engine(engine: Engine) -> Self {
        match engine {
            Engine::Kv => Self::Kv,
            Engine::Sql => Self::Sql,
        }
    }

    pub(crate) fn detect(dir: Option<&Path>) -> Self {
        let Some(dir) = dir else {
            return Self::Unknown;
        };
        if dir.join(sql::SQL_DB_FILE).exists() {
            return Self::Sql;
        }
        if dir.join(store::DB_FILE).exists() || dir.join(legacy::LOG_FILE).exists() {
            return Self::Kv;
        }
        Self::Unknown
    }
}

#[derive(Clone, Debug)]
pub struct CellStat {
    pub class: String,
    pub id: String,
    pub engine: EngineKind,
    pub dir: Option<PathBuf>,
    pub size: u64,
    pub seq: Option<u64>,
    pub cv: Option<u64>,
    pub epoch: Option<u64>,
    pub open_handles: u32,
    pub locked_by: Option<u32>,
    pub owner: Option<Lease>,
    pub quarantined: Option<u64>,
    pub poisoned: Option<String>,
}

pub fn stat(id: &CellId, options: &OpenOptions) -> io::Result<Option<CellStat>> {
    let root = options.state_root().ok();
    let dir = match (options.memory, root) {
        (false, Some(root)) => Some(id.dir(&root)).filter(|dir| dir.is_dir()),
        _ => None,
    };
    let live = registry::live(id);
    if live.is_none() && dir.is_none() {
        return Ok(None);
    }
    let open_handles = live.as_ref().map_or(0, |inner| live_handles(inner));
    let cell = live
        .as_ref()
        .map(|inner| Cell::from_inner(Arc::clone(inner)));
    let probe = cell.as_ref().map(inspect);
    let engine = match (&cell, &dir) {
        (Some(cell), _) => EngineKind::from_engine(cell.engine()),
        (None, dir) => EngineKind::detect(dir.as_deref()),
    };
    Ok(Some(CellStat {
        class: id.class.clone(),
        id: id.id.clone(),
        engine,
        size: dir.as_deref().map_or(0, dir_size),
        locked_by: dir.as_deref().and_then(lock_pid),
        dir,
        open_handles,
        seq: probe.as_ref().and_then(|probe| probe.seq),
        cv: probe.as_ref().and_then(|probe| probe.cv),
        epoch: probe.as_ref().and_then(|probe| probe.epoch),
        owner: probe.and_then(|probe| probe.owner),
        quarantined: cell.as_ref().and_then(Cell::quarantined),
        poisoned: cell.as_ref().and_then(Cell::poisoned),
    }))
}

struct Probe {
    seq: Option<u64>,
    cv: Option<u64>,
    epoch: Option<u64>,
    owner: Option<Lease>,
}

fn inspect(cell: &Cell) -> Probe {
    Probe {
        seq: Some(cell.seq()),
        cv: Some(cell.cv()),
        epoch: Some(cell.epoch()),
        owner: cell.owner().ok().flatten(),
    }
}

fn live_handles(inner: &Arc<crate::cell::CellInner>) -> u32 {
    u32::try_from(Arc::strong_count(inner).saturating_sub(1)).unwrap_or(u32::MAX)
}

pub(crate) fn lock_pid(dir: &Path) -> Option<u32> {
    let path = dir.join(LOCK_FILE);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .ok()?;
    // SAFETY: `file` owns the descriptor for the call; LOCK_NB never blocks.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        // SAFETY: the same descriptor holds the lock we just acquired.
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
        return None;
    }
    let raw = fs::read_to_string(&path).ok()?;
    let pid = raw.trim().parse::<u32>().ok()?;
    Path::new(PROC)
        .join(pid.to_string())
        .exists()
        .then_some(pid)
}

pub(crate) fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| path_size(&entry.path()))
        .sum()
}

fn path_size(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => dir_size(path),
        Ok(meta) => meta.len(),
        Err(_) => 0,
    }
}
