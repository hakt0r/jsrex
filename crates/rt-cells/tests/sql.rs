#![cfg(feature = "sqlite")]

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rt_cells::{open, Cell, CellId, Engine, Migration, OpenOptions, SqlStatement, SqlValue};

static NEXT: AtomicU64 = AtomicU64::new(0);

const SCHEMA: &str = "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL) STRICT";

#[test]
fn a_batch_is_one_sequence_and_one_log_record() {
    let cell = sql_memory("roundtrip");
    assert_eq!(cell.engine(), Engine::Sql);

    let version = cell.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    assert_eq!(version, 1);

    let commit = cell.sql_batch(&[insert(1, "a"), insert(2, "b")]).unwrap();
    assert_eq!((commit.seq, commit.cv), (2, 2));
    assert_eq!(commit.delta.added.len(), 2);
    assert_eq!(cell.export(0).unwrap().len(), 2);
    assert_eq!(cell.export(1).unwrap().len(), 1);

    let rows = cell
        .sql_query("SELECT id, body FROM notes ORDER BY id", &[])
        .unwrap();
    assert_eq!(rows.columns, vec!["id".to_string(), "body".to_string()]);
    assert_eq!(
        rows.rows,
        vec![
            vec![SqlValue::Int(1), SqlValue::Text("a".into())],
            vec![SqlValue::Int(2), SqlValue::Text("b".into())],
        ]
    );
    assert!(cell.sql_query("SELECT * FROM _jsrex_log", &[]).is_err());
}

#[test]
fn a_peer_applies_the_migration_and_converges_idempotently() {
    let source = sql_memory("converge-source");
    source.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    source.sql_batch(&[insert(1, "a"), insert(2, "b")]).unwrap();

    let target = sql_memory("converge-target");
    let segment = source.export(0).unwrap();
    let applied = target.apply_segment(&segment.encode().unwrap()).unwrap();
    assert_eq!(applied.applied, 2);
    assert_eq!((target.seq(), target.cv()), (source.seq(), source.cv()));
    assert_eq!(query_rows(&target), query_rows(&source));
    assert_eq!(user_version(&target), 1);

    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();
    let tail = source.export(target.seq()).unwrap();
    assert_eq!(tail.len(), 1);
    target.apply_segment(&tail.encode().unwrap()).unwrap();
    assert_eq!(target.epoch(), lease.epoch);
    assert_eq!(target.owner().unwrap().unwrap().owner, "node-a");

    let again = target.apply_segment(&segment.encode().unwrap()).unwrap();
    assert_eq!(again.applied, 0);
    assert_eq!(query_rows(&target), query_rows(&source));
}

#[test]
fn a_failed_migration_leaves_the_version_unchanged() {
    let cell = sql_memory("failed-migration");
    let broken = migration(
        1,
        "CREATE TABLE broken (id INTEGER PRIMARY KEY, body TEXT NOT NULL); \
         INSERT INTO missing VALUES (1);",
    );
    let error = cell.sql_migrate(&[broken]).unwrap_err();
    assert!(error.to_string().contains("migration"));

    assert_eq!(user_version(&cell), 0);
    let tables = cell
        .sql_query(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'broken'",
            &[],
        )
        .unwrap();
    assert!(tables.rows.is_empty());
    assert_eq!((cell.seq(), cell.cv()), (0, 0));

    assert_eq!(cell.sql_migrate(&[migration(1, SCHEMA)]).unwrap(), 1);
}

#[test]
fn reopen_preserves_data_and_counters() {
    let (id, root) = sql_disk("reopen");
    let dir = root.join("cells").join("test").join(&id.id);
    let cell = open(id.clone(), sql_options(&root)).unwrap();
    cell.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    cell.sql_batch(&[insert(7, "kept")]).unwrap();
    let counters = (cell.seq(), cell.cv());
    cell.evict().unwrap();

    assert!(dir.join("cell.sqlite").exists());
    assert!(!dir.join("cell.redb").exists());

    let reopened = open(id, sql_options(&root)).unwrap();
    assert_eq!(reopened.engine(), Engine::Sql);
    assert_eq!((reopened.seq(), reopened.cv()), counters);
    assert_eq!(
        query_rows(&reopened),
        vec![vec![SqlValue::Int(7), SqlValue::Text("kept".into())]]
    );
    assert_eq!(user_version(&reopened), 1);
}

#[test]
fn a_fenced_sql_commit_requires_the_live_lease() {
    let (id, root) = sql_disk("fenced");
    let cell = open(
        id,
        OpenOptions {
            engine: Engine::Sql,
            fenced: true,
            ..OpenOptions::at(&root)
        },
    )
    .unwrap();
    let lease = cell.lease("owner", Duration::from_secs(60)).unwrap();
    cell.sql_migrate_with("owner", lease.epoch, &[migration(1, SCHEMA)])
        .unwrap();

    let error = cell.sql_batch(&[insert(1, "a")]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);

    let stale = cell
        .sql_batch_with("owner", lease.epoch + 1, &[insert(1, "a")])
        .unwrap_err();
    assert_eq!(stale.kind(), io::ErrorKind::PermissionDenied);

    cell.sql_batch_with("owner", lease.epoch, &[insert(1, "a")])
        .unwrap();
    assert_eq!(query_rows(&cell).len(), 1);
}

#[test]
fn a_divergent_peer_rejects_the_segment_without_partial_application() {
    let source = sql_memory("conflict-source");
    let target = sql_memory("conflict-target");
    source.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    target.sql_migrate(&[migration(1, SCHEMA)]).unwrap();

    source.sql_batch(&[insert(1, "a")]).unwrap();
    source.sql_batch(&[insert(2, "c")]).unwrap();

    target
        .sql_query("INSERT INTO notes (id, body) VALUES (1, 'b')", &[])
        .unwrap();

    let segment = source.export(1).unwrap();
    let error = target
        .apply_segment(&segment.encode().unwrap())
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("conflict"));

    assert_eq!(target.seq(), 1);
    assert_eq!(
        query_rows(&target),
        vec![vec![SqlValue::Int(1), SqlValue::Text("b".into())]]
    );
}

#[test]
fn a_snapshot_converges_into_a_fresh_cell_and_survives_reopen() {
    let (source_id, source_root) = sql_disk("snapshot-source");
    let source = open(source_id, sql_options(&source_root)).unwrap();
    source.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    source.sql_batch(&[insert(1, "a")]).unwrap();
    source.sql_batch(&[insert(2, "b")]).unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();
    let snapshot = source.export_snapshot().unwrap();

    let (id, root) = sql_disk("snapshot-target");
    let target = open(id.clone(), sql_options(&root)).unwrap();
    let applied = target.apply_snapshot(&snapshot.bytes).unwrap();
    assert_eq!((applied.seq, applied.cv), (snapshot.seq, snapshot.cv));
    assert_eq!(query_rows(&target), query_rows(&source));
    assert_eq!(target.owner().unwrap().unwrap().owner, "node-a");
    assert_eq!(target.epoch(), lease.epoch);
    assert!(target.export(0).unwrap().snapshot_required());
    assert_eq!(target.export(0).unwrap().len(), 0);

    source.sql_batch(&[insert(3, "c")]).unwrap();
    let tail = source.export(target.seq()).unwrap();
    target.apply_segment(&tail.encode().unwrap()).unwrap();
    assert_eq!(query_rows(&target), query_rows(&source));

    target.evict().unwrap();
    let reopened = open(id, sql_options(&root)).unwrap();
    assert_eq!(query_rows(&reopened), query_rows(&source));
    assert_eq!((reopened.seq(), reopened.cv()), (source.seq(), source.cv()));
    assert_eq!(reopened.epoch(), lease.epoch);
}

#[test]
fn snapshot_prunes_the_sql_log_and_keeps_state() {
    let (id, root) = sql_disk("prune");
    let cell = open(id.clone(), sql_options(&root)).unwrap();
    cell.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    cell.sql_batch(&[insert(1, "a")]).unwrap();
    assert_eq!(cell.export(0).unwrap().len(), 2);

    cell.snapshot().unwrap();
    let pruned = cell.export(0).unwrap();
    assert!(pruned.is_empty());
    assert!(pruned.snapshot_required());
    assert_eq!(cell.export(cell.seq()).unwrap().len(), 0);

    let counters = (cell.seq(), cell.cv());
    cell.evict().unwrap();
    let reopened = open(id, sql_options(&root)).unwrap();
    assert_eq!((reopened.seq(), reopened.cv()), counters);
    assert_eq!(
        query_rows(&reopened),
        vec![vec![SqlValue::Int(1), SqlValue::Text("a".into())]]
    );
}

#[test]
fn a_cell_cannot_change_engine() {
    let (id, root) = sql_disk("engine-kv");
    let kv = open(id.clone(), OpenOptions::at(&root)).unwrap();
    kv.put(b"k", b"v").unwrap();
    kv.commit().unwrap();
    kv.evict().unwrap();

    let error = open(id, sql_options(&root)).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);

    let (id, root) = sql_disk("engine-sql");
    let sql = open(id.clone(), sql_options(&root)).unwrap();
    sql.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    sql.evict().unwrap();

    let error = open(id, OpenOptions::at(&root)).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn each_engine_rejects_the_other_surface() {
    let kv = open(unique("kv"), OpenOptions::memory()).unwrap();
    for error in [
        kv.sql_query("SELECT 1", &[]).unwrap_err(),
        kv.sql_batch(&[insert(1, "a")]).unwrap_err(),
        kv.sql_migrate(&[migration(1, SCHEMA)]).unwrap_err(),
    ] {
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(error.to_string().contains("not a SQL cell"));
    }

    let sql = sql_memory("sql-rejects-kv");
    sql.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    for error in [
        sql.get(b"k").unwrap_err(),
        sql.put(b"k", b"v").unwrap_err(),
        sql.delete(b"k").unwrap_err(),
        sql.scan(b"").unwrap_err(),
        sql.watch(b"").err().unwrap(),
        sql.commit().unwrap_err(),
    ] {
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(error.to_string().contains("not a KV cell"));
    }
}

fn migration(version: u32, sql: &str) -> Migration {
    Migration {
        version,
        sql: sql.to_string(),
    }
}

fn insert(id: i64, body: &str) -> SqlStatement {
    SqlStatement {
        sql: "INSERT INTO notes (id, body) VALUES (?1, ?2)".to_string(),
        params: vec![SqlValue::Int(id), SqlValue::Text(body.to_string())],
    }
}

fn query_rows(cell: &Cell) -> Vec<Vec<SqlValue>> {
    cell.sql_query("SELECT id, body FROM notes ORDER BY id", &[])
        .unwrap()
        .rows
}

fn user_version(cell: &Cell) -> i64 {
    let rows = cell.sql_query("PRAGMA user_version", &[]).unwrap().rows;
    match rows.first().and_then(|row| row.first()) {
        Some(SqlValue::Int(version)) => *version,
        other => panic!("unexpected user_version: {other:?}"),
    }
}

#[test]
fn replace_snapshot_checks_the_expected_seq() {
    let (id, state) = sql_disk("rewrite");
    let cell = open(id, sql_options(&state)).unwrap();
    cell.sql_migrate(&[migration(1, SCHEMA)]).unwrap();
    cell.sql_batch(&[insert(1, "a")]).unwrap();
    let base = cell.export_snapshot().unwrap();

    let (scratch_id, scratch_state) = sql_disk("rewrite-scratch");
    let scratch = open(scratch_id, sql_options(&scratch_state)).unwrap();
    scratch.apply_snapshot(&base.bytes).unwrap();
    scratch.sql_batch(&[insert(2, "b")]).unwrap();
    let next = scratch.export_snapshot().unwrap();
    scratch.evict().unwrap();

    let applied = cell.replace_snapshot(&next.bytes, base.seq).unwrap();
    assert_eq!(applied.seq, base.seq + 1);
    let rows = cell
        .sql_query("SELECT id FROM notes ORDER BY id", &[])
        .unwrap();
    assert_eq!(
        rows.rows,
        vec![vec![SqlValue::Int(1)], vec![SqlValue::Int(2)]]
    );

    let error = cell.replace_snapshot(&next.bytes, base.seq).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    cell.evict().unwrap();
}

fn sql_memory(name: &str) -> Cell {
    open(
        unique(name),
        OpenOptions {
            engine: Engine::Sql,
            ..OpenOptions::memory()
        },
    )
    .unwrap()
}

fn sql_disk(name: &str) -> (CellId, PathBuf) {
    let id = unique(name);
    let root = root(name);
    (id, root)
}

fn sql_options(root: &PathBuf) -> OpenOptions {
    OpenOptions {
        engine: Engine::Sql,
        ..OpenOptions::at(root)
    }
}

fn unique(name: &str) -> CellId {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    CellId::new("test", format!("{name}-{}-{n}", std::process::id()))
}

fn root(name: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("jsrex-sql-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}
