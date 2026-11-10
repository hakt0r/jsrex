use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tokio::sync::watch;

use crate::cell::{CellInner, EngineState};
use crate::dirlock::DirLock;
use crate::id::CellId;
use crate::lease::{LeaseRecord, LeaseState, LEASE_KEY};
use crate::options::{Engine, OpenOptions};
use crate::sql;
use crate::state::CellState;
use crate::store::{self, Store};

pub(crate) fn open(
    id: CellId,
    dir: Option<PathBuf>,
    dir_lock: Option<DirLock>,
    options: &OpenOptions,
) -> io::Result<CellInner> {
    let (engine, seq, cv, floor, lease_bytes) = match options.engine {
        Engine::Kv => open_kv(dir.as_deref(), options.memory)?,
        Engine::Sql => open_sql(dir.as_deref(), options.memory)?,
    };
    let mut lease = LeaseState::default();
    if let Some(bytes) = lease_bytes {
        lease.restore(Some(&LeaseRecord::decode(&bytes)?))?;
    }
    Ok(CellInner {
        id,
        dir,
        state: Mutex::new(CellState {
            seq,
            cv,
            floor,
            history_limit: options.history_limit.max(1),
            ..CellState::default()
        }),
        lease: Mutex::new(lease),
        commit_lock: Mutex::new(()),
        engine,
        wake: watch::channel(0).0,
        dir_lock: Mutex::new(dir_lock),
        poison: Mutex::new(None),
        quarantine: Mutex::new(None),
        fenced: options.fenced,
        rotate_after_records: options.rotate_after_records,
        rotate_after_bytes: options.rotate_after_bytes,
    })
}

fn open_kv(
    dir: Option<&Path>,
    memory: bool,
) -> io::Result<(EngineState, u64, u64, u64, Option<Vec<u8>>)> {
    let store = match dir {
        Some(dir) if !memory => {
            std::fs::create_dir_all(dir)?;
            reject_other(dir, sql::SQL_DB_FILE, "SQL")?;
            let store = Store::open(&dir.join(store::DB_FILE))?;
            crate::legacy::import(dir, &store)?;
            store
        }
        _ => Store::memory()?,
    };
    let meta = store.read(store::load_meta)?;
    let lease = store.read(|txn| store::get(txn, LEASE_KEY))?;
    Ok((EngineState::Kv(store), meta.seq, meta.cv, meta.floor, lease))
}

#[cfg(feature = "sqlite")]
fn open_sql(
    dir: Option<&Path>,
    memory: bool,
) -> io::Result<(EngineState, u64, u64, u64, Option<Vec<u8>>)> {
    let store = match dir {
        Some(dir) if !memory => {
            std::fs::create_dir_all(dir)?;
            reject_other(dir, store::DB_FILE, "KV")?;
            sql::Store::open(&dir.join(sql::SQL_DB_FILE))?
        }
        _ => sql::Store::memory()?,
    };
    let meta = store.meta()?;
    let lease = store.lease()?;
    Ok((
        EngineState::Sql(store),
        meta.seq,
        meta.cv,
        meta.floor,
        lease,
    ))
}

#[cfg(not(feature = "sqlite"))]
fn open_sql(
    _dir: Option<&Path>,
    _memory: bool,
) -> io::Result<(EngineState, u64, u64, u64, Option<Vec<u8>>)> {
    Err(sql::unsupported())
}

fn reject_other(dir: &Path, other: &str, kind: &str) -> io::Result<()> {
    if dir.join(other).exists() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("rt-cells: cell is already a {kind} cell"),
        ));
    }
    Ok(())
}
