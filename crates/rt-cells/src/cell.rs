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

    pub fn poisoned(&self) -> Option<String> {
        lock(&self.inner.poison).clone()
    }

    fn check_writable(&self) -> io::Result<()> {
        self.check_not_poisoned()?;
        if lock(&self.inner.quarantine).is_some() {
            return Err(quarantine_error());
        }
        Ok(())
    }

    fn check_not_poisoned(&self) -> io::Result<()> {
        match lock(&self.inner.poison).as_deref() {
            Some(reason) => Err(poisoned(reason)),
            None => Ok(()),
        }
    }

    fn check_evicted(&self) -> io::Result<()> {
        let state = lock(&self.inner.state);
        check_evicted(&state)
    }

    fn poison(&self, reason: impl Into<String>) {
        let mut slot = lock(&self.inner.poison);
        if slot.is_none() {
            *slot = Some(reason.into());
        }
    }

    fn poison_failure(&self, what: &str, error: io::Error) -> io::Error {
        self.poison(format!("rt-cells: {what} failed: {error}"));
        error
    }

    #[cfg(test)]
    pub(crate) fn poison_for_test(&self, reason: &str) {
        self.poison(reason);
    }

    fn persist_lease(&self, record: &LeaseRecord) -> io::Result<()> {
        let bytes = record.encode()?;
        match &self.inner.engine {
            EngineState::Kv(_) => {
                let mut pending = BTreeMap::new();
                pending.insert(LEASE_KEY.to_vec(), Some(bytes));
                let _serial = lock(&self.inner.commit_lock);
                commit::run(&self.inner, pending).map(|_| ())
            }
            #[cfg(feature = "sqlite")]
            EngineState::Sql(store) => crate::sql::lease(&self.inner, store, &bytes),
        }
    }

    pub fn snapshot(&self) -> io::Result<()> {
        self.check_writable()?;
        if self.inner.dir.is_none() {
            return Ok(());
        }
        match &self.inner.engine {
            EngineState::Kv(store) => {
                let _serial = lock(&self.inner.commit_lock);
                self.check_evicted()?;
                let seq = lock(&self.inner.state).seq;
                commit::prune(&self.inner, seq)?;
                if let Err(error) = store.compact() {
                    return Err(self.poison_failure("compact", error));
                }
                Ok(())
            }
            #[cfg(feature = "sqlite")]
            EngineState::Sql(store) => crate::sql::prune(&self.inner, store),
        }
    }

    pub fn evict(&self) -> io::Result<()> {
        let _serial = lock(&self.inner.commit_lock);
        crate::registry::remove_if_same(&self.inner.id, &self.inner);
        *lock(&self.inner.dir_lock) = None;
        {
            let mut state = lock(&self.inner.state);
            state.pending.clear();
            state.inflight.clear();
            state.history.clear();
            state.evicted = true;
        }
        match &self.inner.engine {
            EngineState::Kv(store) => store.close(),
            #[cfg(feature = "sqlite")]
            EngineState::Sql(store) => store.close(),
        }
        bump_wake(&self.inner);
        Ok(())
    }

    pub fn watch(&self, prefix: &[u8]) -> io::Result<crate::watch::Watch> {
        self.inner.store()?;
        let state = lock(&self.inner.state);
        check_evicted(&state)?;
        Ok(crate::watch::Watch::new(
            self.clone(),
            prefix.to_vec(),
            state.seq,
        ))
    }

    pub fn export(&self, from_seq: u64) -> io::Result<Segment> {
        let _serial = lock(&self.inner.commit_lock);
        replicate::export(&self.inner, from_seq)
    }

    pub fn history(&self, from: u64, limit: usize) -> io::Result<crate::history::History> {
        crate::history::read(&self.inner, from, limit)
    }

    pub fn export_snapshot(&self) -> io::Result<SnapshotExport> {
        let _serial = lock(&self.inner.commit_lock);
        replicate::export_snapshot(&self.inner)
    }

    pub fn apply_snapshot(&self, bytes: &[u8]) -> io::Result<Applied> {
        self.check_not_poisoned()?;
        replicate::apply_snapshot(&self.inner, bytes, None)
    }

    pub fn replace_snapshot(&self, bytes: &[u8], expect_seq: u64) -> io::Result<Applied> {
        self.check_not_poisoned()?;
        replicate::apply_snapshot(&self.inner, bytes, Some(expect_seq))
    }

    pub fn apply_segment(&self, bytes: &[u8]) -> io::Result<Applied> {
        self.apply_segment_value(&Segment::decode(bytes)?)
    }

    pub fn apply_file(&self, path: &std::path::Path) -> io::Result<Applied> {
        let bytes = std::fs::read(path)?;
        if crate::snapshot::is_snapshot(&bytes) {
            self.apply_snapshot(&bytes)
        } else {
            self.apply_segment(&bytes)
        }
    }

    pub fn apply(&self, segment: &Segment) -> io::Result<Applied> {
        self.apply_segment_value(segment)
    }

    fn apply_segment_value(&self, segment: &Segment) -> io::Result<Applied> {
        self.check_writable()?;
        replicate::apply_segment(&self.inner, segment)
    }

    pub fn sql_batch(&self, statements: &[SqlStatement]) -> io::Result<Commit> {
        self.sql_batch_with("", 0, statements)
    }

    pub fn sql_batch_with(
        &self,
        owner: &str,
        epoch: u64,
        statements: &[SqlStatement],
    ) -> io::Result<Commit> {
        self.check_writable()?;
        #[cfg(feature = "sqlite")]
        {
            let store = self.inner.engine.sql_store()?;
            if !self.inner.fenced {
                return crate::sql::batch(&self.inner, store, statements);
            }
            if owner.is_empty() {
                return Err(fenced_without_lease());
            }
            let mut lease = lock(&self.inner.lease);
            lease.verify(owner, epoch, SystemTime::now())?;
            crate::sql::batch(&self.inner, store, statements)
        }
        #[cfg(not(feature = "sqlite"))]
        {
            let _ = (owner, epoch, statements);
            match self.inner.engine.engine() {
                Engine::Kv => Err(not_sql()),
                Engine::Sql => Err(crate::sql::unsupported()),
            }
        }
    }

    pub fn sql_query(&self, sql: &str, params: &[SqlValue]) -> io::Result<SqlRows> {
        self.sql_query_with(sql, params, false, 0)
    }

    pub fn sql_query_read_only(
        &self,
        sql: &str,
        params: &[SqlValue],
        limit: usize,
    ) -> io::Result<SqlRows> {
        self.sql_query_with(sql, params, true, limit)
    }

    pub fn sql_query_limited(
        &self,
        sql: &str,
        params: &[SqlValue],
        limit: usize,
    ) -> io::Result<SqlRows> {
        self.sql_query_with(sql, params, false, limit)
    }

    fn sql_query_with(
        &self,
        sql: &str,
        params: &[SqlValue],
        read_only: bool,
        limit: usize,
    ) -> io::Result<SqlRows> {
        #[cfg(feature = "sqlite")]
        {
            let store = self.inner.engine.sql_store()?;
            match read_only {
                true => store.query_read_only(sql, params, limit),
                false => store.query_limited(sql, params, limit),
            }
        }
        #[cfg(not(feature = "sqlite"))]
        {
            let _ = (sql, params, read_only, limit);
            match self.inner.engine.engine() {
                Engine::Kv => Err(not_sql()),
                Engine::Sql => Err(crate::sql::unsupported()),
            }
        }
    }

    pub fn sql_migrate(&self, migrations: &[Migration]) -> io::Result<u32> {
        self.sql_migrate_with("", 0, migrations)
    }

    pub fn sql_migrate_with(
        &self,
        owner: &str,
        epoch: u64,
        migrations: &[Migration],
    ) -> io::Result<u32> {
        self.check_writable()?;
        #[cfg(feature = "sqlite")]
        {
            let store = self.inner.engine.sql_store()?;
            if !self.inner.fenced {
                return crate::sql::migrate(&self.inner, store, migrations);
            }
            if owner.is_empty() {
                return Err(fenced_without_lease());
            }
            let mut lease = lock(&self.inner.lease);
            lease.verify(owner, epoch, SystemTime::now())?;
            crate::sql::migrate(&self.inner, store, migrations)
        }
        #[cfg(not(feature = "sqlite"))]
        {
            let _ = (owner, epoch, migrations);
            match self.inner.engine.engine() {
                Engine::Kv => Err(not_sql()),
                Engine::Sql => Err(crate::sql::unsupported()),
            }
        }
    }
}

impl Cell {
    pub(crate) fn wake(&self) -> watch::Receiver<u64> {
        self.inner.wake.subscribe()
    }
}

impl Clone for Cell {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

pub(crate) fn load(
    id: CellId,
    dir: Option<PathBuf>,
    dir_lock: Option<DirLock>,
    options: &OpenOptions,
) -> io::Result<CellInner> {
    crate::load::open(id, dir, dir_lock, options)
}

fn take_pending(inner: &CellInner) -> io::Result<BTreeMap<Vec<u8>, Option<Vec<u8>>>> {
    let mut state = lock(&inner.state);
    check_evicted(&state)?;
    Ok(state.take_pending())
}

pub(crate) fn check_evicted(state: &CellState) -> io::Result<()> {
    if state.evicted {
        return Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "rt-cells: cell has been evicted",
        ));
    }
    Ok(())
}

fn check_live(inner: &CellInner) -> io::Result<()> {
    let state = lock(&inner.state);
    check_evicted(&state)
}

pub(crate) fn bump_wake(inner: &CellInner) {
    inner
        .wake
        .send_modify(|version| *version = version.wrapping_add(1));
}

fn poisoned(reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("rt-cells: cell is poisoned: {reason}"),
    )
}

fn quarantine_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        "rt-cells: cell is quarantined; resync required",
    )
}

fn fenced_without_lease() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "rt-cells: fenced cell requires a lease on commit",
    )
}

#[cfg(feature = "sqlite")]
pub(crate) fn not_kv() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "rt-cells: not a KV cell")
}

pub(crate) fn not_sql() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "rt-cells: not a SQL cell")
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
