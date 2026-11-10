//! SQL snapshot wire format: `magic[11] = "JSEXSQLSNAP"`, `version u32 = 1`,
//! `seq/cv/floor/epoch u64`, `lease_len u32 | lease`, `image_len u64`,
//! `crc32 u32`, then a compact SQLite image produced by `VACUUM INTO`.
//! Apply is logical: the image is opened read-only and its user schema and rows
//! are copied into the live connection inside one transaction, so `:memory:` and
//! file cells share one path and no file is swapped under an open handle.

use std::io::{self, Write};
use std::path::Path;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Transaction};

use crate::crc::crc32;
use crate::sql::record::invalid;
use crate::sql::schema::{self, Meta};
use crate::sql::types::SqlValue;
use crate::sql::value;

const MAGIC: &[u8; 11] = b"JSEXSQLSNAP";
const VERSION: u32 = 1;
const FIXED_HEADER: usize = MAGIC.len() + 4 + 8 * 4 + 4;
const MAX_IMAGE: usize = 1 << 30;
const MAX_LEASE: usize = 1 << 20;

pub(crate) struct Snapshot {
    pub seq: u64,
    pub cv: u64,
    pub floor: u64,
    pub epoch: u64,
    pub lease: Option<Vec<u8>>,
    pub image: Vec<u8>,
}

pub(crate) fn encode(snapshot: &Snapshot) -> io::Result<Vec<u8>> {
    let lease = snapshot.lease.as_deref().unwrap_or_default();
    let lease_len = u32::try_from(lease.len()).map_err(|_| invalid("lease record too large"))?;
    let mut out = Vec::with_capacity(FIXED_HEADER + lease.len() + 12 + snapshot.image.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&snapshot.seq.to_le_bytes());
    out.extend_from_slice(&snapshot.cv.to_le_bytes());
    out.extend_from_slice(&snapshot.floor.to_le_bytes());
    out.extend_from_slice(&snapshot.epoch.to_le_bytes());
    out.extend_from_slice(&lease_len.to_le_bytes());
    out.extend_from_slice(lease);
    out.extend_from_slice(&(snapshot.image.len() as u64).to_le_bytes());
    out.extend_from_slice(&crc32(&snapshot.image).to_le_bytes());
    out.extend_from_slice(&snapshot.image);
    Ok(out)
}

pub(crate) fn decode(bytes: &[u8]) -> io::Result<Snapshot> {
    if bytes.len() < FIXED_HEADER {
        return Err(invalid("truncated sql snapshot header"));
    }
    if &bytes[..MAGIC.len()] != MAGIC {
        return Err(invalid("bad sql snapshot magic"));
    }
    let version = u32::from_le_bytes(read_array(bytes, MAGIC.len())?);
    if version != VERSION {
        return Err(invalid(&format!(
            "unsupported sql snapshot version {version} (supported: {VERSION})"
        )));
    }
    let seq = u64::from_le_bytes(read_array(bytes, 15)?);
    let cv = u64::from_le_bytes(read_array(bytes, 23)?);
    let floor = u64::from_le_bytes(read_array(bytes, 31)?);
    let epoch = u64::from_le_bytes(read_array(bytes, 39)?);
    let lease_len = u32::from_le_bytes(read_array(bytes, 47)?) as usize;
    if lease_len > MAX_LEASE {
        return Err(invalid("sql snapshot lease is too large"));
    }
    let lease_at = FIXED_HEADER;
    let image_at = lease_at
        .checked_add(lease_len)
        .ok_or_else(|| invalid("sql snapshot length overflow"))?;
    let footer_at = image_at
        .checked_add(12)
        .ok_or_else(|| invalid("sql snapshot length overflow"))?;
    if footer_at > bytes.len() {
        return Err(invalid("truncated sql snapshot"));
    }
    let image_len = usize::try_from(u64::from_le_bytes(read_array(bytes, image_at)?))
        .map_err(|_| invalid("sql snapshot image is too large"))?;
    if image_len > MAX_IMAGE {
        return Err(invalid("sql snapshot image is too large"));
    }
    let crc = u32::from_le_bytes(read_array(bytes, image_at + 8)?);
    let body_at = footer_at;
    if bytes.len() != body_at + image_len {
        return Err(invalid("truncated or trailing sql snapshot bytes"));
    }
    let image = &bytes[body_at..];
    if crc32(image) != crc {
        return Err(invalid("sql snapshot checksum mismatch"));
    }
    let lease = (lease_len > 0).then(|| bytes[lease_at..image_at].to_vec());
    Ok(Snapshot {
        seq,
        cv,
        floor,
        epoch,
        lease,
        image: image.to_vec(),
    })
}

pub(crate) fn export_image(conn: &Connection, dir: Option<&Path>) -> io::Result<Vec<u8>> {
    let path = temp_path(dir, "export");
    let _ = std::fs::remove_file(&path);
    let quoted = path.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{quoted}'"))
        .map_err(|error| self::failed("vacuum", error))?;
    let bytes = std::fs::read(&path)?;
    let _ = std::fs::remove_file(&path);
    Ok(bytes)
}

pub(crate) fn restore(
    conn: &mut Connection,
    image: &[u8],
    lease: Option<&[u8]>,
    meta: &Meta,
    dir: Option<&Path>,
) -> io::Result<()> {
    let path = temp_path(dir, "restore");
    write_image(&path, image)?;
    let source = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| self::failed("open image", error))?;
    let result = copy(conn, &source, lease, meta);
    drop(source);
    let _ = std::fs::remove_file(&path);
    result
}

fn copy(
    conn: &mut Connection,
    source: &Connection,
    lease: Option<&[u8]>,
    meta: &Meta,
) -> io::Result<()> {
    let entries = schema_entries(source)?;
    let tables: Vec<String> = entries
        .iter()
        .filter(|entry| entry.kind == "table")
        .map(|entry| entry.name.clone())
        .collect();
    let version = schema::read_user_version(source)?;
    let rows = read_tables(source, &tables)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| self::failed("restore begin", error))?;
    drop_user_objects(&tx)?;
    for entry in &entries {
        tx.execute_batch(&entry.sql)
            .map_err(|error| self::failed("restore schema", error))?;
    }
    for (table, columns, values) in &rows {
        insert_rows(&tx, table, *columns, values)?;
    }
    copy_sequence(&tx, source)?;
    schema::clear_log(&tx)?;
    schema::write_meta(
        &tx,
        &Meta {
            schema: version,
            ..*meta
        },
    )?;
    if let Some(bytes) = lease {
        schema::write_lease(&tx, bytes)?;
    }
    tx.commit()
        .map_err(|error| self::failed("restore commit", error))
}

struct SchemaEntry {
    kind: String,
    name: String,
    sql: String,
}

fn schema_entries(source: &Connection) -> io::Result<Vec<SchemaEntry>> {
    let mut statement = source
        .prepare(
            "SELECT type, name, sql FROM sqlite_master
              WHERE sql IS NOT NULL
                AND name NOT LIKE '\\_jsrex\\_%' ESCAPE '\\'
                AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
                AND UPPER(sql) NOT LIKE 'CREATE VIRTUAL%'
              ORDER BY CASE type
                         WHEN 'table' THEN 0
                         WHEN 'index' THEN 1
                         WHEN 'trigger' THEN 2
                         ELSE 3
                       END, rowid",
        )
        .map_err(|error| self::failed("read schema", error))?;
    let rows = statement
        .query_map([], |row| {
            Ok(SchemaEntry {
                kind: row.get(0)?,
                name: row.get(1)?,
                sql: row.get(2)?,
            })
        })
        .map_err(|error| self::failed("read schema", error))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|error| self::failed("read schema", error))?);
    }
    Ok(out)
}

fn drop_user_objects(tx: &Transaction<'_>) -> io::Result<()> {
    let mut statement = tx
        .prepare(
            "SELECT type, name FROM sqlite_master
              WHERE type IN ('view', 'table')
                AND name NOT LIKE '\\_jsrex\\_%' ESCAPE '\\'
                AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
              ORDER BY CASE type WHEN 'view' THEN 0 ELSE 1 END",
        )
        .map_err(|error| self::failed("list objects", error))?;
    let objects = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|error| self::failed("list objects", error))?;
    let mut statements = Vec::new();
    for object in objects {
        let (kind, name) = object.map_err(|error| self::failed("list objects", error))?;
        let keyword = if kind == "view" { "VIEW" } else { "TABLE" };
        statements.push(format!("DROP {keyword} IF EXISTS {}", quote(&name)));
    }
    for statement in statements {
        tx.execute_batch(&statement)
            .map_err(|error| self::failed("drop object", error))?;
    }
    Ok(())
}

fn read_tables(
    source: &Connection,
    tables: &[String],
) -> io::Result<Vec<(String, usize, Vec<Vec<SqlValue>>)>> {
    let mut out = Vec::with_capacity(tables.len());
    for table in tables {
        let sql = format!("SELECT * FROM {}", quote(table));
        let mut statement = source
            .prepare(&sql)
            .map_err(|error| self::failed("select table", error))?;
        let columns = statement.column_count();
        let mut rows = statement
            .query([])
            .map_err(|error| self::failed("select table", error))?;
        let mut values = Vec::new();
        while let Some(row) = rows.next().map_err(|error| self::failed("step", error))? {
            let mut values_row = Vec::with_capacity(columns);
            for index in 0..columns {
                let value: ValueRef<'_> = row
                    .get_ref(index)
                    .map_err(|error| self::failed("read column", error))?;
                values_row.push(value::from_ref(value)?);
            }
            values.push(values_row);
        }
        out.push((table.clone(), columns, values));
    }
    Ok(out)
}

fn insert_rows(
    tx: &Transaction<'_>,
    table: &str,
    columns: usize,
    rows: &[Vec<SqlValue>],
) -> io::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let placeholders = (1..=columns)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("INSERT INTO {} VALUES ({placeholders})", quote(table));
    let mut statement = tx
        .prepare(&sql)
        .map_err(|error| self::failed("prepare insert", error))?;
    for row in rows {
        let values = value::to_values(row);
        statement
            .execute(rusqlite::params_from_iter(values.iter()))
            .map_err(|error| self::failed("insert row", error))?;
    }
    Ok(())
}

fn copy_sequence(tx: &Transaction<'_>, source: &Connection) -> io::Result<()> {
    if !has_table(source, "sqlite_sequence")? || !has_table(tx, "sqlite_sequence")? {
        return Ok(());
    }
    let mut statement = source
        .prepare("SELECT name, seq FROM sqlite_sequence")
        .map_err(|error| self::failed("read sequence", error))?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|error| self::failed("read sequence", error))?;
    let mut entries = Vec::new();
    for row in rows {
        entries.push(row.map_err(|error| self::failed("read sequence", error))?);
    }
    for (name, seq) in entries {
        tx.execute("DELETE FROM sqlite_sequence WHERE name = ?1", [&name])
            .map_err(|error| self::failed("write sequence", error))?;
        tx.execute(
            "INSERT INTO sqlite_sequence (name, seq) VALUES (?1, ?2)",
            rusqlite::params![name, seq],
        )
        .map_err(|error| self::failed("write sequence", error))?;
    }
    Ok(())
}

fn has_table(conn: &Connection, name: &str) -> io::Result<bool> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .map_err(|error| self::failed("read schema", error))?;
    Ok(count > 0)
}

fn write_image(path: &Path, image: &[u8]) -> io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(image)?;
    file.sync_all()
}

fn temp_path(dir: Option<&Path>, tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!(".jsrex-sql-{tag}-{}-{n}.db", std::process::id());
    match dir {
        Some(dir) => dir.join(name),
        None => std::env::temp_dir().join(name),
    }
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn read_array<const N: usize>(bytes: &[u8], at: usize) -> io::Result<[u8; N]> {
    let end = at
        .checked_add(N)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| invalid("truncated sql snapshot"))?;
    bytes[at..end]
        .try_into()
        .map_err(|_| invalid("truncated sql snapshot"))
}

fn failed(what: &str, error: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::Other,
        format!("rt-cells: sql {what} failed: {error}"),
    )
}
