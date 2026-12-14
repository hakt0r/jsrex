use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::hooks::{AuthContext, Authorization};
use rusqlite::{params_from_iter, Connection};

use super::schema::{self, Meta};
use super::types::{SqlRows, SqlValue};
use super::value;

const MAX_QUERY_ROWS: usize = 10_000;

pub(crate) struct Store {
    conn: Mutex<Option<Connection>>,
    reserved: Arc<AtomicBool>,
}

impl Store {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let conn = Connection::open(path).map_err(|error| failed("open", error))?;
        Self::install(conn)
    }

    pub(crate) fn memory() -> io::Result<Self> {
        let conn = Connection::open_in_memory().map_err(|error| failed("open", error))?;
        Self::install(conn)
    }

    fn install(mut conn: Connection) -> io::Result<Self> {
        let reserved = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&reserved);
        conn.authorizer(Some(move |context: AuthContext<'_>| {
            if flag.load(Ordering::SeqCst) && schema::touches_reserved(context.action) {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }))
        .map_err(|error| failed("authorizer", error))?;
        schema::initialize(&conn)?;
        Ok(Self {
            conn: Mutex::new(Some(conn)),
            reserved,
        })
    }

    pub(crate) fn close(&self) {
        let mut guard = self.lock();
        *guard = None;
    }

    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> io::Result<T>) -> io::Result<T> {
        let guard = self.lock();
        let conn = guard.as_ref().ok_or_else(closed)?;
        f(conn)
    }

    pub(crate) fn write<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut guard = self.lock();
        let conn = guard.as_mut().ok_or_else(closed)?;
        f(conn)
    }

    pub(crate) fn meta(&self) -> io::Result<Meta> {
        self.read(schema::read_meta)
    }

    pub(crate) fn lease(&self) -> io::Result<Option<Vec<u8>>> {
        self.read(schema::read_lease)
    }

    pub(crate) fn query_read_only(
        &self,
        sql: &str,
        params: &[SqlValue],
        limit: usize,
    ) -> io::Result<SqlRows> {
        self.query_with(sql, params, true, limit)
    }

    pub(crate) fn query_limited(
        &self,
        sql: &str,
        params: &[SqlValue],
        limit: usize,
    ) -> io::Result<SqlRows> {
        self.query_with(sql, params, false, limit)
    }

    fn query_with(
        &self,
        sql: &str,
        params: &[SqlValue],
        read_only: bool,
        limit: usize,
    ) -> io::Result<SqlRows> {
        let guard = self.lock();
        let conn = guard.as_ref().ok_or_else(closed)?;
        let _reserved = Reserved::new(&self.reserved);
        let limit = limit.min(MAX_QUERY_ROWS);
        match read_only {
            true => run_read_only(conn, sql, params, limit),
            false => run_query(conn, sql, params, limit),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<Connection>> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn run_read_only(
    conn: &Connection,
    sql: &str,
    params: &[SqlValue],
    limit: usize,
) -> io::Result<SqlRows> {
    set_query_only(conn, true)?;
    let out = run_query(conn, sql, params, limit);
    let restored = set_query_only(conn, false);
    match out {
        Ok(rows) => restored.map(|()| rows),
        Err(error) => Err(error),
    }
}

fn set_query_only(conn: &Connection, on: bool) -> io::Result<()> {
    let value = if on { 1i64 } else { 0i64 };
    conn.pragma_update(None, "query_only", value)
        .map_err(|error| failed("query_only", error))
}

fn run_query(
    conn: &Connection,
    sql: &str,
    params: &[SqlValue],
    limit: usize,
) -> io::Result<SqlRows> {
    let mut statement = conn
        .prepare(sql)
        .map_err(|error| failed("prepare", error))?;
    let columns: Vec<String> = statement
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let values = value::to_values(params);
    let mut rows = statement
        .query(params_from_iter(values.iter()))
        .map_err(|error| failed("query", error))?;
    let max = match limit {
        0 => usize::MAX,
        limit => limit,
    };
    let mut out = Vec::new();
    let mut truncated = false;
    while let Some(row) = rows.next().map_err(|error| failed("step", error))? {
        if out.len() >= max {
            truncated = true;
            break;
        }
        let mut row_values = Vec::with_capacity(columns.len());
        for index in 0..columns.len() {
            let value = row
                .get_ref(index)
                .map_err(|error| failed("read column", error))?;
            row_values.push(value::from_ref(value)?);
        }
        out.push(row_values);
    }
    Ok(SqlRows {
        columns,
        rows: out,
        truncated,
    })
}

struct Reserved<'a>(&'a AtomicBool);

impl<'a> Reserved<'a> {
    fn new(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(flag)
    }
}

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "rt-cells: cell has been evicted")
}

pub(crate) fn failed(what: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("rt-cells: sql {what} failed: {error}"),
    )
}
