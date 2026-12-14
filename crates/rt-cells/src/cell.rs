use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use tokio::sync::watch;

use crate::dirlock::DirLock;
use crate::id::CellId;
use crate::lease::{is_reserved, Lease, LeaseRecord, LeaseState, LEASE_KEY};
use crate::options::{Engine, OpenOptions};
use crate::segment::Segment;
use crate::sql::{Migration, SqlRows, SqlStatement, SqlValue};
use crate::state::{self, Applied, CellState, Commit, SnapshotExport};
use crate::store::{self, Store};
use crate::{commit, replicate};

const MAX_SCAN_PAGE: usize = 1000;

pub(crate) enum EngineState {
    Kv(Store),
    #[cfg(feature = "sqlite")]
    Sql(crate::sql::Store),
}

impl EngineState {
    pub(crate) fn engine(&self) -> Engine {
        match self {
            Self::Kv(_) => Engine::Kv,
            #[cfg(feature = "sqlite")]
            Self::Sql(_) => Engine::Sql,
        }
    }

    pub(crate) fn store(&self) -> io::Result<&Store> {
        match self {
            Self::Kv(store) => Ok(store),
            #[cfg(feature = "sqlite")]
            Self::Sql(_) => Err(not_kv()),
        }
    }

    #[cfg(feature = "sqlite")]
    pub(crate) fn sql_store(&self) -> io::Result<&crate::sql::Store> {
        match self {
            Self::Sql(store) => Ok(store),
            Self::Kv(_) => Err(not_sql()),
        }
    }
}

pub struct Cell {
    inner: Arc<CellInner>,
}

pub(crate) struct CellInner {
    pub(crate) id: CellId,
    pub(crate) dir: Option<PathBuf>,
    pub(crate) state: Mutex<CellState>,
    pub(crate) lease: Mutex<LeaseState>,
    pub(crate) commit_lock: Mutex<()>,
    pub(crate) engine: EngineState,
    pub(crate) wake: watch::Sender<u64>,
    pub(crate) dir_lock: Mutex<Option<DirLock>>,
    pub(crate) poison: Mutex<Option<String>>,
    pub(crate) quarantine: Mutex<Option<u64>>,
    pub(crate) fenced: bool,
    pub(crate) rotate_after_records: u64,
    pub(crate) rotate_after_bytes: u64,
}

impl CellInner {
    pub(crate) fn store(&self) -> io::Result<&Store> {
        self.engine.store()
    }
}

impl Cell {
    pub(crate) fn from_inner(inner: Arc<CellInner>) -> Self {
        Self { inner }
    }

    pub(crate) fn inner(&self) -> &Arc<CellInner> {
        &self.inner
    }

    pub fn id(&self) -> &CellId {
        &self.inner.id
    }

    pub fn engine(&self) -> Engine {
        self.inner.engine.engine()
    }

    pub fn seq(&self) -> u64 {
        lock(&self.inner.state).seq
    }

    pub fn cv(&self) -> u64 {
        lock(&self.inner.state).cv
    }

    pub fn epoch(&self) -> u64 {
        lock(&self.inner.lease).epoch()
    }

    pub fn lease(&self, owner: &str, ttl: Duration) -> io::Result<Lease> {
        self.check_writable()?;
        let mut lease = lock(&self.inner.lease);
        check_live(&self.inner)?;
        let before = lease.clone();
        let (reply, record) = lease.acquire(owner, ttl, SystemTime::now())?;
        if let Err(error) = self.persist_lease(&record) {
            *lease = before;
            return Err(error);
        }
        Ok(reply)
    }

    pub fn renew(&self, owner: &str, epoch: u64, ttl: Duration) -> io::Result<Lease> {
        self.check_writable()?;
        let mut lease = lock(&self.inner.lease);
        check_live(&self.inner)?;
        let before = lease.clone();
        let (reply, record) = lease.renew(owner, epoch, ttl, SystemTime::now())?;
        if let Err(error) = self.persist_lease(&record) {
            *lease = before;
            return Err(error);
        }
        Ok(reply)
    }

    pub fn release(&self, owner: &str, epoch: u64) -> io::Result<()> {
        self.check_writable()?;
        let mut lease = lock(&self.inner.lease);
        check_live(&self.inner)?;
        let before = lease.clone();
        let record = lease.release(owner, epoch, SystemTime::now())?;
        if let Err(error) = self.persist_lease(&record) {
            *lease = before;
            return Err(error);
        }
        Ok(())
    }

    pub fn quarantine(&self, peer_seq: u64) -> io::Result<()> {
        self.check_evicted()?;
        {
            let mut state = lock(&self.inner.state);
            state.pending.clear();
            state.inflight.clear();
        }
        *lock(&self.inner.quarantine) = Some(peer_seq);
        Ok(())
    }

    pub fn quarantined(&self) -> Option<u64> {
        *lock(&self.inner.quarantine)
    }

    pub fn owner(&self) -> io::Result<Option<Lease>> {
        let mut lease = lock(&self.inner.lease);
        check_live(&self.inner)?;
        Ok(lease.observe(SystemTime::now()))
    }

    pub fn apply_lease_record(&self, record: &LeaseRecord) -> io::Result<()> {
        let mut lease = lock(&self.inner.lease);
        check_live(&self.inner)?;
        let bytes = record.encode()?;
        let before = lease.clone();
        lease.apply_record(record)?;
        let _serial = lock(&self.inner.commit_lock);
        let written = self
            .check_evicted()
            .and_then(|_| replicate::write_lease(&self.inner, &bytes));
        if let Err(error) = written {
            *lease = before;
            return Err(error);
        }
        Ok(())
    }

    pub fn put_if(&self, owner: &str, epoch: u64, key: &[u8], value: &[u8]) -> io::Result<()> {
        self.inner.store()?;
        self.check_writable()?;
        let mut lease = lock(&self.inner.lease);
        lease.verify(owner, epoch, SystemTime::now())?;
        let mut state = lock(&self.inner.state);
        check_evicted(&state)?;
        state.put(key, value)
    }

    pub fn delete_if(&self, owner: &str, epoch: u64, key: &[u8]) -> io::Result<()> {
        let mut lease = lock(&self.inner.lease);
        lease.verify(owner, epoch, SystemTime::now())?;
        self.delete_key(key)
    }

    pub fn get(&self, key: &[u8]) -> io::Result<Option<Vec<u8>>> {
        let store = self.inner.store()?;
        let overlay = {
            let state = lock(&self.inner.state);
            check_evicted(&state)?;
            state.lookup(key)
        };
        if let Some(value) = overlay {
            return Ok(value);
        }
        if is_reserved(key) {
            return Ok(None);
        }
        store.read(|txn| store::get(txn, key))
    }

    pub fn put(&self, key: &[u8], value: &[u8]) -> io::Result<()> {
        self.inner.store()?;
        self.check_writable()?;
        let mut state = lock(&self.inner.state);
        check_evicted(&state)?;
        state.put(key, value)
    }

    pub fn delete(&self, key: &[u8]) -> io::Result<()> {
        self.delete_key(key)
    }

    fn delete_key(&self, key: &[u8]) -> io::Result<()> {
        self.inner.store()?;
        self.check_writable()?;
        state::validate_key(key)?;
        let pending = {
            let state = lock(&self.inner.state);
            check_evicted(&state)?;
            state.lookup(key)
        };
        if pending.is_none() && !self.exists(key)? {
            return Ok(());
        }
        let mut state = lock(&self.inner.state);
        check_evicted(&state)?;
        state.delete(key)
    }

    fn exists(&self, key: &[u8]) -> io::Result<bool> {
        Ok(self
            .inner
            .store()?
            .read(|txn| store::get(txn, key))?
            .is_some())
    }

    pub fn scan(&self, prefix: &[u8]) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let store = self.inner.store()?;
        let overlay = {
            let state = lock(&self.inner.state);
            check_evicted(&state)?;
            state.overlay()
        };
        let mut out = store.read(|txn| store::scan(txn, prefix))?;
        for (key, op) in overlay {
            if !key.starts_with(prefix) {
                continue;
            }
            match op {
                Some(value) => {
                    out.insert(key, value);
                }
                None => {
                    out.remove(&key);
                }
            }
        }
        Ok(out.into_iter().collect())
    }

    pub fn scan_page(
        &self,
        prefix: &[u8],
        after: Option<&[u8]>,
        limit: usize,
    ) -> io::Result<(Vec<(Vec<u8>, Vec<u8>)>, Option<Vec<u8>>)> {
        let limit = limit.clamp(1, MAX_SCAN_PAGE);
        let store = self.inner.store()?;
        let overlay = {
            let state = lock(&self.inner.state);
            check_evicted(&state)?;
            state.overlay()
        };
        let cap = limit.saturating_add(1).saturating_add(overlay.len());
        let mut out = store.read(|txn| store::scan_page(txn, prefix, after, cap))?;
        for (key, op) in overlay {
            if !key.starts_with(prefix) || after.is_some_and(|after| key.as_slice() <= after) {
                continue;
            }
            match op {
                Some(value) => {
                    out.insert(key, value);
                }
                None => {
                    out.remove(&key);
                }
            }
        }
        let mut rows: Vec<_> = out.into_iter().collect();
        if rows.len() <= limit {
            return Ok((rows, None));
        }
        rows.truncate(limit);
        let next = rows.last().map(|(key, _)| key.clone());
        Ok((rows, next))
    }

    pub fn commit(&self) -> io::Result<Commit> {
        self.commit_with("", 0)
    }

    pub fn commit_with(&self, owner: &str, epoch: u64) -> io::Result<Commit> {
        self.inner.store()?;
        self.check_writable()?;
        if !self.inner.fenced {
            return self.commit_serialized();
        }
        if owner.is_empty() {
            return Err(fenced_without_lease());
        }
        let mut lease = lock(&self.inner.lease);
        lease.verify(owner, epoch, SystemTime::now())?;
        self.commit_serialized()
    }

    fn commit_serialized(&self) -> io::Result<Commit> {
        let _serial = lock(&self.inner.commit_lock);
        let pending = take_pending(&self.inner)?;
        commit::run(&self.inner, pending)
    }




























}

mod poisoned;
pub(crate) use poisoned::*;
