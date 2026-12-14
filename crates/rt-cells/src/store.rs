use std::collections::BTreeMap;
use std::io;
use std::ops::Bound::{Excluded, Included, Unbounded};
use std::path::Path;
use std::sync::{PoisonError, RwLock, RwLockReadGuard};

#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};

use redb::backends::InMemoryBackend;
use redb::{
    CompactionMode, Database, DatabaseError, Durability, Range, ReadTransaction, ReadableDatabase,
    ReadableTable, ReadableTableMetadata, Table, TableDefinition, WriteTransaction,
};

pub(crate) const DB_FILE: &str = "cell.redb";
pub(crate) const DATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("data");
pub(crate) const LOG: TableDefinition<u64, &[u8]> = TableDefinition::new("log");
pub(crate) const META: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");

type DataTable<'txn> = Table<'txn, &'static [u8], &'static [u8]>;
type MetaTable<'txn> = Table<'txn, &'static str, &'static [u8]>;

const SEQ: &str = "seq";
const CV: &str = "cv";
const FLOOR: &str = "floor";
const BYTES: &str = "bytes";
const STATE_KEYS: [(&str, u64); 4] = [(SEQ, 0), (CV, 0), (FLOOR, 0), (BYTES, 0)];

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Meta {
    pub seq: u64,
    pub cv: u64,
    pub floor: u64,
    pub bytes: u64,
}

pub(crate) struct Store {
    db: RwLock<Option<Database>>,
    #[cfg(test)]
    fail_write: AtomicBool,
}

impl Store {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let db = Database::create(path).map_err(open_error)?;
        Self::install(db)
    }

    pub(crate) fn memory() -> io::Result<Self> {
        let db = redb::Builder::new()
            .create_with_backend(InMemoryBackend::new())
            .map_err(open_error)?;
        Self::install(db)
    }

    fn install(db: Database) -> io::Result<Self> {
        let store = Self {
            db: RwLock::new(Some(db)),
            #[cfg(test)]
            fail_write: AtomicBool::new(false),
        };
        store.initialize()?;
        Ok(store)
    }

    fn initialize(&self) -> io::Result<()> {
        self.write(|txn| {
            txn.open_table(DATA)
                .map_err(|error| failed("open data", error))?;
            txn.open_table(LOG)
                .map_err(|error| failed("open log", error))?;
            let mut meta = txn
                .open_table(META)
                .map_err(|error| failed("open meta", error))?;
            for (key, value) in STATE_KEYS {
                let missing = meta
                    .get(key)
                    .map_err(|error| failed("read meta", error))?
                    .is_none();
                if missing {
                    let bytes = value.to_le_bytes();
                    meta.insert(key, bytes.as_slice())
                        .map_err(|error| failed("write meta", error))?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn read<T>(
        &self,
        f: impl FnOnce(&ReadTransaction) -> io::Result<T>,
    ) -> io::Result<T> {
        let guard = self.open_db()?;
        let db = guard.as_ref().ok_or_else(closed)?;
        let txn = db.begin_read().map_err(|error| failed("read", error))?;
        f(&txn)
    }

    pub(crate) fn write<T>(
        &self,
        f: impl FnOnce(&WriteTransaction) -> io::Result<T>,
    ) -> io::Result<T> {
        #[cfg(test)]
        if self.fail_write.swap(false, Ordering::SeqCst) {
            return Err(failed("write", "injected failure"));
        }
        let guard = self.open_db()?;
        let db = guard.as_ref().ok_or_else(closed)?;
        let mut txn = db.begin_write().map_err(|error| failed("write", error))?;
        txn.set_durability(Durability::Immediate)
            .map_err(|error| failed("durability", error))?;
        let out = f(&txn)?;
        txn.commit().map_err(|error| failed("commit", error))?;
        Ok(out)
    }

    pub(crate) fn compact(&self) -> io::Result<()> {
        let mut guard = self.db.write().unwrap_or_else(PoisonError::into_inner);
        let db = guard.as_mut().ok_or_else(closed)?;
        db.compact(CompactionMode::Balanced)
            .map_err(|error| failed("compact", error))?;
        Ok(())
    }

    pub(crate) fn close(&self) {
        let mut guard = self.db.write().unwrap_or_else(PoisonError::into_inner);
        *guard = None;
    }

    fn open_db(&self) -> io::Result<RwLockReadGuard<'_, Option<Database>>> {
        let guard = self.db.read().unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            return Err(closed());
        }
        Ok(guard)
    }

    #[cfg(test)]
    pub(crate) fn fail_next_write(&self) {
        self.fail_write.store(true, Ordering::SeqCst);
    }
}

pub(crate) fn load_meta(txn: &ReadTransaction) -> io::Result<Meta> {
    let meta = txn
        .open_table(META)
        .map_err(|error| failed("open meta", error))?;
    meta_values(&meta)
}

pub(crate) fn load_meta_write(txn: &WriteTransaction) -> io::Result<Meta> {
    let meta = txn
        .open_table(META)
        .map_err(|error| failed("open meta", error))?;
    meta_values(&meta)
}

fn meta_values<T: ReadableTable<&'static str, &'static [u8]>>(meta: &T) -> io::Result<Meta> {
    Ok(Meta {
        seq: read_u64(meta, SEQ)?,
        cv: read_u64(meta, CV)?,
        floor: read_u64(meta, FLOOR)?,
        bytes: read_u64(meta, BYTES)?,
    })
}

pub(crate) fn store_meta(txn: &WriteTransaction, meta: &Meta) -> io::Result<()> {
    let mut table = txn
        .open_table(META)
        .map_err(|error| failed("open meta", error))?;
    write_u64(&mut table, SEQ, meta.seq)?;
    write_u64(&mut table, CV, meta.cv)?;
    write_u64(&mut table, FLOOR, meta.floor)?;
    write_u64(&mut table, BYTES, meta.bytes)
}

pub(crate) fn log_records(
    txn: &ReadTransaction,
    after: u64,
    limit: usize,
) -> io::Result<Vec<(u64, Vec<u8>)>> {
    let table = txn
        .open_table(LOG)
        .map_err(|error| failed("open log", error))?;
    let mut out = Vec::new();
    let entries = table
        .range((Excluded(after), Unbounded))
        .map_err(|error| failed("read log", error))?;
    for entry in entries {
        let (seq, body) = entry.map_err(|error| failed("read log", error))?;
        out.push((seq.value(), body.value().to_vec()));
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn log_len(txn: &ReadTransaction) -> io::Result<u64> {
    let table = txn
        .open_table(LOG)
        .map_err(|error| failed("open log", error))?;
    table.len().map_err(|error| failed("log length", error))
}

pub(crate) fn get(txn: &ReadTransaction, key: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let table = txn
        .open_table(DATA)
        .map_err(|error| failed("open data", error))?;
    table_value(&table, key)
}

pub(crate) fn table_value<T: ReadableTable<&'static [u8], &'static [u8]>>(
    table: &T,
    key: &[u8],
) -> io::Result<Option<Vec<u8>>> {
    let entry = table.get(key).map_err(|error| failed("read data", error))?;
    Ok(entry.map(|guard| guard.value().to_vec()))
}

pub(crate) fn insert(table: &mut DataTable<'_>, key: &[u8], value: &[u8]) -> io::Result<()> {
    table
        .insert(key, value)
        .map(|_| ())
        .map_err(|error| failed("write data", error))
}

pub(crate) fn remove(table: &mut DataTable<'_>, key: &[u8]) -> io::Result<()> {
    table
        .remove(key)
        .map(|_| ())
        .map_err(|error| failed("write data", error))
}

pub(crate) fn apply_pending(
    table: &mut DataTable<'_>,
    pending: &BTreeMap<Vec<u8>, Option<Vec<u8>>>,
) -> io::Result<()> {
    for (key, op) in pending {
        match op {
            Some(value) => insert(table, key, value)?,
            None => remove(table, key)?,
        }
    }
    Ok(())
}

pub(crate) fn has_data(store: &Store) -> io::Result<bool> {
    store.read(|txn| {
        let table = txn
            .open_table(DATA)
            .map_err(|error| failed("open data", error))?;
        let len = table.len().map_err(|error| failed("data length", error))?;
        Ok(len > 0)
    })
}

pub(crate) fn install_legacy(
    txn: &WriteTransaction,
    data: &BTreeMap<Vec<u8>, Vec<u8>>,
    seq: u64,
    cv: u64,
    floor: u64,
    bytes: u64,
) -> io::Result<()> {
    let mut table = txn
        .open_table(DATA)
        .map_err(|error| failed("open data", error))?;
    for (key, value) in data {
        table
            .insert(key.as_slice(), value.as_slice())
            .map_err(|error| failed("import data", error))?;
    }
    let mut meta = txn
        .open_table(META)
        .map_err(|error| failed("open meta", error))?;
    write_u64(&mut meta, SEQ, seq)?;
    write_u64(&mut meta, CV, cv)?;
    write_u64(&mut meta, FLOOR, floor)?;
    write_u64(&mut meta, BYTES, bytes)?;
    Ok(())
}

pub(crate) fn scan(txn: &ReadTransaction, prefix: &[u8]) -> io::Result<BTreeMap<Vec<u8>, Vec<u8>>> {
    let table = txn
        .open_table(DATA)
        .map_err(|error| failed("open data", error))?;
    let mut out = BTreeMap::new();
    match upper_bound(prefix) {
        Some(end) => drain(
            &mut out,
            table
                .range(prefix..end.as_slice())
                .map_err(|error| failed("scan", error))?,
        )?,
        None => drain(
            &mut out,
            table
                .range(prefix..)
                .map_err(|error| failed("scan", error))?,
        )?,
    }
    Ok(out)
}

pub(crate) fn scan_page(
    txn: &ReadTransaction,
    prefix: &[u8],
    after: Option<&[u8]>,
    cap: usize,
) -> io::Result<BTreeMap<Vec<u8>, Vec<u8>>> {
    let table = txn
        .open_table(DATA)
        .map_err(|error| failed("open data", error))?;
    let start = match after {
        Some(after) => Excluded(after),
        None => Included(prefix),
    };
    let end_key = upper_bound(prefix);
    let end = match end_key.as_deref() {
        Some(end) => Excluded(end),
        None => Unbounded,
    };
    let mut out = BTreeMap::new();
    for entry in table
        .range((start, end))
        .map_err(|error| failed("scan", error))?
    {
        let (key, value) = entry.map_err(|error| failed("scan", error))?;
        let key = key.value();
        if !key.starts_with(prefix) || crate::lease::is_reserved(key) {
            continue;
        }
        out.insert(key.to_vec(), value.value().to_vec());
        if out.len() >= cap {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn scan_all(txn: &ReadTransaction) -> io::Result<BTreeMap<Vec<u8>, Vec<u8>>> {
    let table = txn
        .open_table(DATA)
        .map_err(|error| failed("open data", error))?;
    let mut out = BTreeMap::new();
    let entries = table
        .range(..)
        .map_err(|error| failed("scan", error))?;
    for entry in entries {
        let (key, value) = entry.map_err(|error| failed("scan", error))?;
        out.insert(key.value().to_vec(), value.value().to_vec());
    }
    Ok(out)
}

fn drain(
    out: &mut BTreeMap<Vec<u8>, Vec<u8>>,
    entries: Range<'_, &'static [u8], &'static [u8]>,
) -> io::Result<()> {
    for entry in entries {
        let (key, value) = entry.map_err(|error| failed("scan", error))?;
        let key = key.value();
        if crate::lease::is_reserved(key) {
            continue;
        }
        out.insert(key.to_vec(), value.value().to_vec());
    }
    Ok(())
}

pub(crate) fn upper_bound(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut end = prefix.to_vec();
    loop {
        match end.pop()? {
            0xFF => continue,
            byte => {
                end.push(byte + 1);
                return Some(end);
            }
        }
    }
}

fn read_u64<T: ReadableTable<&'static str, &'static [u8]>>(
    table: &T,
    key: &str,
) -> io::Result<u64> {
    let entry = table.get(key).map_err(|error| failed("read meta", error))?;
    let Some(guard) = entry else {
        return Ok(0);
    };
    match <[u8; 8]>::try_from(guard.value()) {
        Ok(bytes) => Ok(u64::from_le_bytes(bytes)),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("rt-cells: corrupt meta value for {key}"),
        )),
    }
}

fn write_u64(table: &mut MetaTable<'_>, key: &str, value: u64) -> io::Result<()> {
    let bytes = value.to_le_bytes();
    table
        .insert(key, bytes.as_slice())
        .map(|_| ())
        .map_err(|error| failed("write meta", error))
}

pub(crate) fn failed(what: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("rt-cells: {what} failed: {error}"),
    )
}

fn open_error(error: DatabaseError) -> io::Error {
    match error {
        DatabaseError::DatabaseAlreadyOpen => io::Error::new(
            io::ErrorKind::WouldBlock,
            "rt-cells: cell database is locked by another owner",
        ),
        error => failed("open", error),
    }
}

fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "rt-cells: cell has been evicted")
}
