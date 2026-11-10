use std::io;

use super::{root, unique};
use crate::options::OpenOptions;
use crate::{open, stat, EngineKind};

fn keys(rows: &[(Vec<u8>, Vec<u8>)]) -> Vec<String> {
    rows.iter()
        .map(|(key, _)| String::from_utf8_lossy(key).into_owned())
        .collect()
}

#[test]
fn exclusive_open_refuses_a_live_handle_and_recovers_after_close() {
    let id = unique("exclusive");
    let options = OpenOptions {
        exclusive: true,
        ..OpenOptions::memory()
    };
    let cell = open(id.clone(), options.clone()).unwrap();

    let error = match open(id.clone(), options.clone()) {
        Ok(_) => panic!("expected the exclusive second open to fail"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert!(error.to_string().contains("already open"));

    cell.evict().unwrap();
    open(id, options).unwrap();
}

#[test]
fn stat_does_not_create_a_cell() {
    let id = unique("stat-absent");
    let state = root("stat-absent");

    assert!(stat(&id, &OpenOptions::at(&state)).unwrap().is_none());
    assert!(!id.dir(&state).exists());
}

#[test]
fn stat_reports_files_and_live_handles() {
    let id = unique("stat-open");
    let state = root("stat-open");
    let options = OpenOptions::at(&state);
    let cell = open(id.clone(), options.clone()).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();

    let open_stat = stat(&id, &options).unwrap().unwrap();
    assert_eq!(open_stat.engine, EngineKind::Kv);
    assert_eq!(open_stat.open_handles, 1);
    assert_eq!((open_stat.seq, open_stat.cv), (Some(1), Some(1)));
    assert_eq!(open_stat.locked_by, Some(std::process::id()));
    assert!(open_stat.size > 0);
    assert!(open_stat
        .dir
        .as_deref()
        .is_some_and(std::path::Path::is_dir));

    drop(cell);
    let closed = stat(&id, &options).unwrap().unwrap();
    assert_eq!(closed.open_handles, 0);
    assert_eq!(closed.engine, EngineKind::Kv);
    assert_eq!((closed.seq, closed.cv, closed.epoch), (None, None, None));
    assert!(closed.owner.is_none());
    assert_eq!(closed.locked_by, None, "a stale LOCK file is not a lock");
}

#[test]
fn scan_page_pages_with_an_exclusive_after_and_merges_pending() {
    let cell = open(unique("scan-page"), OpenOptions::memory()).unwrap();
    for key in ["a", "b", "c", "d", "e"] {
        cell.put(key.as_bytes(), key.as_bytes()).unwrap();
    }
    cell.commit().unwrap();
    cell.put(b"bb", b"bb").unwrap();
    cell.delete(b"c").unwrap();

    let (rows, next) = cell.scan_page(b"", None, 2).unwrap();
    assert_eq!(keys(&rows), ["a", "b"]);
    assert_eq!(next.as_deref(), Some(b"b".as_slice()));

    let (rows, next) = cell.scan_page(b"", Some(b"b"), 10).unwrap();
    assert_eq!(keys(&rows), ["bb", "d", "e"]);
    assert_eq!(next, None);

    let (rows, next) = cell.scan_page(b"", Some(b"b"), 1).unwrap();
    assert_eq!(keys(&rows), ["bb"]);
    assert_eq!(next.as_deref(), Some(b"bb".as_slice()));
}

#[test]
fn scan_page_skips_reserved_keys_and_keeps_the_prefix() {
    let cell = open(unique("scan-page-prefix"), OpenOptions::memory()).unwrap();
    cell.lease("node-a", std::time::Duration::from_secs(60))
        .unwrap();
    cell.put(b"story:a", b"1").unwrap();
    cell.put(b"story:b", b"2").unwrap();
    cell.put(b"page:1", b"home").unwrap();
    cell.commit().unwrap();

    let (rows, next) = cell.scan_page(b"story:", None, 10).unwrap();
    assert_eq!(keys(&rows), ["story:a", "story:b"]);
    assert_eq!(next, None);
}

#[cfg(feature = "sqlite")]
mod sql {
    use super::*;
    use crate::options::Engine;

    fn sql_cell(name: &str) -> crate::Cell {
        let options = OpenOptions {
            engine: Engine::Sql,
            ..OpenOptions::memory()
        };
        open(unique(name), options).unwrap()
    }

    fn statement(sql: &str) -> crate::SqlStatement {
        crate::SqlStatement {
            sql: sql.to_string(),
            params: Vec::new(),
        }
    }

    #[test]
    fn read_only_queries_reject_writes() {
        let cell = sql_cell("sql-read-only");
        cell.sql_batch(&[statement("create table t (id integer primary key)")])
            .unwrap();
        cell.sql_batch(&[statement("insert into t (id) values (1)")])
            .unwrap();

        for sql in [
            "insert into t (id) values (2)",
            "update t set id = 3",
            "delete from t",
            "create table other (id integer)",
        ] {
            let error = cell.sql_query_read_only(sql, &[], 0).unwrap_err();
            assert!(error.to_string().contains("readonly"));
        }

        let rows = cell.sql_query("select id from t", &[]).unwrap();
        assert_eq!(rows.rows.len(), 1);
    }

    #[test]
    fn limit_reports_truncation_after_limit_plus_one() {
        let cell = sql_cell("sql-limit");
        cell.sql_batch(&[statement("create table t (id integer primary key)")])
            .unwrap();
        for id in 1..=5 {
            cell.sql_batch(&[statement(&format!("insert into t (id) values ({id})"))])
                .unwrap();
        }

        let rows = cell
            .sql_query_limited("select id from t order by id", &[], 3)
            .unwrap();
        assert_eq!(rows.rows.len(), 3);
        assert!(rows.truncated);

        let rows = cell
            .sql_query_limited("select id from t order by id", &[], 5)
            .unwrap();
        assert_eq!(rows.rows.len(), 5);
        assert!(!rows.truncated);
    }
}
