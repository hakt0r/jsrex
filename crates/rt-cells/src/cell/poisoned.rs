use super::*;

impl Cell {
    pub fn poisoned(&self) -> Option<String> {
        lock(&self.inner.poison).clone()
    }
    pub(crate) fn check_writable(&self) -> io::Result<()> {
        self.check_not_poisoned()?;
        if lock(&self.inner.quarantine).is_some() {
            return Err(quarantine_error());
        }
        Ok(())
    }
    pub(crate) fn check_not_poisoned(&self) -> io::Result<()> {
        match lock(&self.inner.poison).as_deref() {
            Some(reason) => Err(poisoned(reason)),
            None => Ok(()),
        }
    }
    pub(crate) fn check_evicted(&self) -> io::Result<()> {
        let state = lock(&self.inner.state);
        check_evicted(&state)
    }
    pub(crate) fn poison(&self, reason: impl Into<String>) {
        let mut slot = lock(&self.inner.poison);
        if slot.is_none() {
            *slot = Some(reason.into());
        }
    }
    pub(crate) fn poison_failure(&self, what: &str, error: io::Error) -> io::Error {
        self.poison(format!("rt-cells: {what} failed: {error}"));
        error
    }
    #[cfg(test)]
    pub(crate) fn poison_for_test(&self, reason: &str) {
        self.poison(reason);
    }
    pub(crate) fn persist_lease(&self, record: &LeaseRecord) -> io::Result<()> {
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
    pub(crate) fn apply_segment_value(&self, segment: &Segment) -> io::Result<Applied> {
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
    pub(crate) fn sql_query_with(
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


pub(crate) fn take_pending(inner: &CellInner) -> io::Result<BTreeMap<Vec<u8>, Option<Vec<u8>>>> {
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


pub(crate) fn check_live(inner: &CellInner) -> io::Result<()> {
    let state = lock(&inner.state);
    check_evicted(&state)
}


pub(crate) fn bump_wake(inner: &CellInner) {
    inner
        .wake
        .send_modify(|version| *version = version.wrapping_add(1));
}


pub(crate) fn poisoned(reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("rt-cells: cell is poisoned: {reason}"),
    )
}


pub(crate) fn quarantine_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        "rt-cells: cell is quarantined; resync required",
    )
}


pub(crate) fn fenced_without_lease() -> io::Error {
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
