use std::io;

use rusqlite::hooks::AuthAction;
use rusqlite::{params, Connection, OptionalExtension};

use super::record::invalid;

const SEQ: &str = "seq";
const CV: &str = "cv";
const FLOOR: &str = "floor";
const SCHEMA: &str = "schema";
const LEASE: &str = "lease";

const CREATE_LOG: &str = "CREATE TABLE IF NOT EXISTS _jsrex_log (
    seq  INTEGER PRIMARY KEY,
    kind INTEGER NOT NULL,
    body BLOB NOT NULL
) STRICT";
const CREATE_META: &str = "CREATE TABLE IF NOT EXISTS _jsrex_meta (
    key   TEXT PRIMARY KEY,
    value BLOB NOT NULL
) STRICT";
const PRAGMAS: &str =
    "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=0; PRAGMA foreign_keys=OFF;";

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Meta {
    pub seq: u64,
    pub cv: u64,
    pub floor: u64,
    pub schema: u32,
}

pub(crate) struct LogRow {
    pub seq: u64,
    pub kind: u8,
    pub body: Vec<u8>,
}

pub(crate) fn initialize(conn: &Connection) -> io::Result<()> {
    conn.execute_batch(PRAGMAS)
        .map_err(|error| failed("pragmas", error))?;
    conn.execute_batch(CREATE_LOG)
        .map_err(|error| failed("create log", error))?;
    conn.execute_batch(CREATE_META)
        .map_err(|error| failed("create meta", error))?;
    for key in [SEQ, CV, FLOOR, SCHEMA] {
        conn.execute(
            "INSERT OR IGNORE INTO _jsrex_meta (key, value) VALUES (?1, ?2)",
            params![key, 0u64.to_le_bytes().to_vec()],
        )
        .map_err(|error| failed("seed meta", error))?;
    }
    let meta = read_meta(conn)?;
    let user = read_user_version(conn)?;
    sync_schema(conn, meta.schema, user)
}

fn sync_schema(conn: &Connection, meta: u32, user: u32) -> io::Result<()> {
    let version = meta.max(user);
    if version != meta {
        write_blob(conn, SCHEMA, &u64::from(version).to_le_bytes())?;
    }
    if version != user {
        conn.pragma_update(None, "user_version", i64::from(version))
            .map_err(|error| failed("set user_version", error))?;
    }
    Ok(())
}

pub(crate) fn read_meta(conn: &Connection) -> io::Result<Meta> {
    Ok(Meta {
        seq: read_u64(conn, SEQ)?,
        cv: read_u64(conn, CV)?,
        floor: read_u64(conn, FLOOR)?,
        schema: read_schema(conn)?,
    })
}

pub(crate) fn write_meta(conn: &Connection, meta: &Meta) -> io::Result<()> {
    write_u64(conn, SEQ, meta.seq)?;
    write_u64(conn, CV, meta.cv)?;
    write_u64(conn, FLOOR, meta.floor)?;
    write_u64(conn, SCHEMA, u64::from(meta.schema))?;
    conn.pragma_update(None, "user_version", i64::from(meta.schema))
        .map_err(|error| failed("set user_version", error))
}

pub(crate) fn read_schema(conn: &Connection) -> io::Result<u32> {
    let raw = read_u64(conn, SCHEMA)?;
    u32::try_from(raw).map_err(|_| invalid("schema version does not fit in u32"))
}

pub(crate) fn read_user_version(conn: &Connection) -> io::Result<u32> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|error| failed("read user_version", error))?;
    u32::try_from(version).map_err(|_| invalid("user_version does not fit in u32"))
}

pub(crate) fn write_user_version(conn: &Connection, version: u32) -> io::Result<()> {
    conn.pragma_update(None, "user_version", i64::from(version))
        .map_err(|error| failed("set user_version", error))
}

pub(crate) fn read_lease(conn: &Connection) -> io::Result<Option<Vec<u8>>> {
    read_blob(conn, LEASE)
}

pub(crate) fn write_lease(conn: &Connection, bytes: &[u8]) -> io::Result<()> {
    write_blob(conn, LEASE, bytes)
}

pub(crate) fn log_rows(conn: &Connection, from: u64, to: u64) -> io::Result<Vec<LogRow>> {
    let mut statement = conn
        .prepare("SELECT seq, kind, body FROM _jsrex_log WHERE seq > ?1 AND seq <= ?2 ORDER BY seq")
        .map_err(|error| failed("prepare log", error))?;
    let rows = statement
        .query_map(params![to_i64(from)?, to_i64(to)?], |row| {
            Ok(LogRow {
                seq: row.get::<_, i64>(0)? as u64,
                kind: row.get::<_, i64>(1)? as u8,
                body: row.get(2)?,
            })
        })
        .map_err(|error| failed("read log", error))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|error| failed("read log", error))?);
    }
    Ok(out)
}

pub(crate) fn append_log(conn: &Connection, seq: u64, kind: u8, body: &[u8]) -> io::Result<()> {
    conn.execute(
        "INSERT INTO _jsrex_log (seq, kind, body) VALUES (?1, ?2, ?3)",
        params![to_i64(seq)?, i64::from(kind), body],
    )
    .map(|_| ())
    .map_err(|error| failed("append log", error))
}

pub(crate) fn prune_log(conn: &Connection, floor: u64) -> io::Result<()> {
    conn.execute(
        "DELETE FROM _jsrex_log WHERE seq <= ?1",
        params![to_i64(floor)?],
    )
    .map(|_| ())
    .map_err(|error| failed("prune log", error))
}

pub(crate) fn clear_log(conn: &Connection) -> io::Result<()> {
    conn.execute("DELETE FROM _jsrex_log", [])
        .map(|_| ())
        .map_err(|error| failed("clear log", error))
}

pub(crate) fn user_tables(conn: &Connection) -> io::Result<Vec<String>> {
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
              WHERE type = 'table'
                AND name NOT LIKE '\\_jsrex\\_%' ESCAPE '\\'
                AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
                AND UPPER(COALESCE(sql, '')) NOT LIKE 'CREATE VIRTUAL%'
              ORDER BY name",
        )
        .map_err(|error| failed("discover tables", error))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|error| failed("discover tables", error))?;
    let mut tables = Vec::new();
    for row in rows {
        tables.push(row.map_err(|error| failed("discover tables", error))?);
    }
    Ok(tables)
}

pub(crate) fn validate_primary_keys(conn: &Connection) -> io::Result<()> {
    for table in user_tables(conn)? {
        validate_primary_key(conn, &table)?;
    }
    Ok(())
}

fn validate_primary_key(conn: &Connection, table: &str) -> io::Result<()> {
    let sql = format!("PRAGMA table_info({})", quote(table));
    let mut statement = conn
        .prepare(&sql)
        .map_err(|error| failed("read table info", error))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)? != 0,
                row.get::<_, i64>(5)? != 0,
            ))
        })
        .map_err(|error| failed("read table info", error))?;
    let mut keys = Vec::new();
    for row in rows {
        let (name, decl, not_null, is_key) =
            row.map_err(|error| failed("read table info", error))?;
        if is_key {
            keys.push((name, decl, not_null));
        }
    }
    if keys.is_empty() {
        return Err(invalid(&format!(
            "table {table} needs a NOT NULL PRIMARY KEY"
        )));
    }
    if keys.len() == 1 && keys[0].1.eq_ignore_ascii_case("INTEGER") {
        return Ok(());
    }
    if let Some((name, _, _)) = keys.iter().find(|(_, _, not_null)| !not_null) {
        return Err(invalid(&format!(
            "table {table} primary key column {name} must be NOT NULL"
        )));
    }
    Ok(())
}

pub(crate) fn touches_reserved(action: AuthAction<'_>) -> bool {
    let reserved = |name: &str| name.starts_with("_jsrex_");
    match action {
        AuthAction::CreateIndex { table_name, .. }
        | AuthAction::CreateTable { table_name }
        | AuthAction::CreateTempIndex { table_name, .. }
        | AuthAction::CreateTempTable { table_name }
        | AuthAction::CreateTempTrigger { table_name, .. }
        | AuthAction::CreateTrigger { table_name, .. }
        | AuthAction::Delete { table_name }
        | AuthAction::DropIndex { table_name, .. }
        | AuthAction::DropTable { table_name }
        | AuthAction::DropTempIndex { table_name, .. }
        | AuthAction::DropTempTable { table_name }
        | AuthAction::DropTempTrigger { table_name, .. }
        | AuthAction::DropTrigger { table_name, .. }
        | AuthAction::Insert { table_name }
        | AuthAction::Read { table_name, .. }
        | AuthAction::Update { table_name, .. }
        | AuthAction::AlterTable { table_name, .. }
        | AuthAction::Analyze { table_name }
        | AuthAction::CreateVtable { table_name, .. }
        | AuthAction::DropVtable { table_name, .. } => reserved(table_name),
        _ => false,
    }
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn read_u64(conn: &Connection, key: &str) -> io::Result<u64> {
    match read_blob(conn, key)? {
        None => Ok(0),
        Some(bytes) => match <[u8; 8]>::try_from(bytes.as_slice()) {
            Ok(array) => Ok(u64::from_le_bytes(array)),
            Err(_) => Err(invalid(&format!("corrupt meta value for {key}"))),
        },
    }
}

fn write_u64(conn: &Connection, key: &str, value: u64) -> io::Result<()> {
    write_blob(conn, key, &value.to_le_bytes())
}

fn read_blob(conn: &Connection, key: &str) -> io::Result<Option<Vec<u8>>> {
    conn.query_row(
        "SELECT value FROM _jsrex_meta WHERE key = ?1",
        params![key],
        |row| row.get::<_, Vec<u8>>(0),
    )
    .optional()
    .map_err(|error| failed("read meta", error))
}

fn write_blob(conn: &Connection, key: &str, value: &[u8]) -> io::Result<()> {
    conn.execute(
        "INSERT INTO _jsrex_meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .map(|_| ())
    .map_err(|error| failed("write meta", error))
}

fn to_i64(value: u64) -> io::Result<i64> {
    i64::try_from(value).map_err(|_| invalid("counter exceeds i64"))
}

fn failed(what: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("rt-cells: sql {what} failed: {error}"),
    )
}
