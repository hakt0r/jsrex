use std::time::Duration;

use super::unique;
use crate::options::OpenOptions;
use crate::{open, HistoryOp};

fn kv_history(name: &str) -> crate::Cell {
    let cell = open(unique(name), OpenOptions::memory()).unwrap();
    cell.put(b"a", b"one").unwrap();
    cell.commit().unwrap();
    cell.delete(b"a").unwrap();
    cell.put(b"b", b"two").unwrap();
    cell.commit().unwrap();
    cell
}

fn sizes(ops: &[HistoryOp]) -> Vec<Option<u64>> {
    ops.iter().map(|op| op.size).collect()
}

#[test]
fn kv_history_returns_put_and_delete_ops() {
    let cell = kv_history("history-kv");
    let history = cell.history(0, 100).unwrap();

    assert_eq!((history.floor, history.seq), (0, 2));
    assert_eq!(history.commits.len(), 2);
    assert_eq!(
        history.commits[0].ops,
        vec![HistoryOp {
            key: b"a".to_vec(),
            size: Some(3),
            deleted: false,
        }]
    );
    assert_eq!(
        history.commits[1].ops,
        vec![
            HistoryOp {
                key: b"a".to_vec(),
                size: None,
                deleted: true,
            },
            HistoryOp {
                key: b"b".to_vec(),
                size: Some(3),
                deleted: false,
            },
        ]
    );
    assert_eq!(sizes(&history.commits[1].ops), [None, Some(3)]);
}

#[test]
fn history_filters_from_and_caps_limit() {
    let cell = kv_history("history-window");
    let tail = cell.history(1, 100).unwrap();
    assert_eq!(tail.commits.len(), 1);
    assert_eq!(tail.commits[0].seq, 2);

    let capped = cell.history(0, 1).unwrap();
    assert_eq!(capped.commits.len(), 1);
    assert_eq!(capped.commits[0].seq, 1);

    assert_eq!(
        cell.history(0, 0).unwrap().commits.len(),
        1,
        "limit clamps to 1"
    );
    assert_eq!(
        cell.history(0, 5000).unwrap().commits.len(),
        2,
        "limit clamps to 1000"
    );
    assert!(cell.history(2, 100).unwrap().commits.is_empty());
}

#[test]
fn history_skips_reserved_keys() {
    let cell = open(unique("history-reserved"), OpenOptions::memory()).unwrap();
    cell.lease("node-a", Duration::from_secs(60)).unwrap();
    let history = cell.history(0, 100).unwrap();

    assert_eq!(history.commits.len(), 1);
    assert!(history.commits[0].ops.is_empty());
}

#[test]
fn history_survives_a_reopen() {
    let id = unique("history-reopen");
    let state = super::root("history-reopen");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.evict().unwrap();

    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    let history = reopened.history(0, 100).unwrap();
    assert_eq!(history.commits.len(), 1);
    assert_eq!(history.commits[0].ops[0].key, b"k");
}

#[cfg(feature = "sqlite")]
mod sql {
    use super::*;
    use crate::options::Engine;
    use crate::SqlStatement;

    fn statement(sql: &str) -> SqlStatement {
        SqlStatement {
            sql: sql.to_string(),
            params: Vec::new(),
        }
    }

    #[test]
    fn history_returns_sql_commits() {
        let options = OpenOptions {
            engine: Engine::Sql,
            ..OpenOptions::memory()
        };
        let cell = open(unique("history-sql"), options).unwrap();
        cell.sql_batch(&[statement("create table t (id integer primary key)")])
            .unwrap();
        cell.sql_batch(&[statement("insert into t (id) values (1)")])
            .unwrap();

        let history = cell.history(0, 100).unwrap();
        assert_eq!(history.seq, 2);
        assert_eq!(history.floor, 0);
        assert_eq!(
            history
                .commits
                .iter()
                .map(|commit| commit.seq)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(history.commits[0].cv, 1);
    }
}
