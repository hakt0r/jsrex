use std::io::{self, Read};

use rusqlite::fallible_streaming_iterator::FallibleStreamingIterator;
use rusqlite::hooks::Action;
use rusqlite::session::{ChangesetIter, Session};
use rusqlite::types::ValueRef;
use rusqlite::{params_from_iter, Connection, Transaction, TransactionBehavior};

use crate::cell::{bump_wake, check_evicted, lock, CellInner};
use crate::sql::record::{self, KIND_CHANGESET, KIND_LEASE, KIND_MIGRATION};
use crate::sql::schema::{self, Meta};
use crate::sql::types::{Migration, SqlStatement};
use crate::sql::value;
use crate::sql::{store, Store};
use crate::state::{Commit, Delta};

pub(crate) fn batch(
    inner: &CellInner,
    store: &Store,
    statements: &[SqlStatement],
) -> io::Result<Commit> {
    let _serial = lock(&inner.commit_lock);
    let (seq, cv) = next(inner)?;
    let delta = store.write(|conn| {
        let tx = begin(conn)?;
        let meta = schema::read_meta(&tx)?;
        let changeset = capture(&tx, statements)?;
        let delta = changeset_delta(&changeset);
        schema::append_log(&tx, seq, KIND_CHANGESET, &record::log_body(cv, &changeset))?;
        schema::write_meta(
            &tx,
            &Meta {
                seq,
                cv,
                floor: meta.floor,
                schema: meta.schema,
            },
        )?;
        tx.commit()
            .map_err(|error| store::failed("commit", error))?;
        Ok(delta)
    })?;
    Ok(finish(inner, seq, cv, delta))
}

pub(crate) fn migrate(
    inner: &CellInner,
    store: &Store,
    migrations: &[Migration],
) -> io::Result<u32> {
    let _serial = lock(&inner.commit_lock);
    let (mut seq, mut cv) = {
        let state = lock(&inner.state);
        check_evicted(&state)?;
        (state.seq, state.cv)
    };
    let version = store.write(|conn| {
        let mut version = schema::read_user_version(conn)?;
        for migration in migrations {
            if migration.version <= version {
                continue;
            }
            seq = seq
                .checked_add(1)
                .ok_or_else(|| io::Error::other("rt-cells: sequence counter overflow"))?;
            cv = cv
                .checked_add(1)
                .ok_or_else(|| io::Error::other("rt-cells: sequence counter overflow"))?;
            apply_migration(conn, seq, cv, migration, &mut version)?;
            finish(inner, seq, cv, Delta::default());
        }
        Ok(version)
    })?;
    Ok(version)
}

fn apply_migration(
    conn: &mut Connection,
    seq: u64,
    cv: u64,
    migration: &Migration,
    version: &mut u32,
) -> io::Result<()> {
    let tx = begin(conn)?;
    let meta = schema::read_meta(&tx)?;
    tx.execute_batch(&migration.sql)
        .map_err(|error| store::failed("migration", error))?;
    schema::validate_primary_keys(&tx)?;
    schema::write_user_version(&tx, migration.version)?;
    let payload = record::encode_migration(migration.version, &migration.sql);
    schema::append_log(&tx, seq, KIND_MIGRATION, &record::log_body(cv, &payload))?;
    schema::write_meta(
        &tx,
        &Meta {
            seq,
            cv,
            floor: meta.floor,
            schema: migration.version,
        },
    )?;
    tx.commit()
        .map_err(|error| store::failed("migration commit", error))?;
    *version = migration.version;
    Ok(())
}

pub(crate) fn lease(inner: &CellInner, store: &Store, bytes: &[u8]) -> io::Result<()> {
    let _serial = lock(&inner.commit_lock);
    let (seq, cv) = next(inner)?;
    store.write(|conn| {
        let tx = begin(conn)?;
        let meta = schema::read_meta(&tx)?;
        schema::append_log(&tx, seq, KIND_LEASE, &record::log_body(cv, bytes))?;
        schema::write_lease(&tx, bytes)?;
        schema::write_meta(
            &tx,
            &Meta {
                seq,
                cv,
                floor: meta.floor,
                schema: meta.schema,
            },
        )?;
        tx.commit()
            .map_err(|error| store::failed("lease commit", error))
    })?;
    finish(inner, seq, cv, Delta::default());
    Ok(())
}

pub(crate) fn prune(inner: &CellInner, store: &Store) -> io::Result<()> {
    let _serial = lock(&inner.commit_lock);
    let seq = {
        let state = lock(&inner.state);
        check_evicted(&state)?;
        state.seq
    };
    store.write(|conn| {
        let tx = begin(conn)?;
        let meta = schema::read_meta(&tx)?;
        schema::prune_log(&tx, seq)?;
        schema::write_meta(&tx, &Meta { floor: seq, ..meta })?;
        tx.commit()
            .map_err(|error| store::failed("prune commit", error))
    })?;
    store.read(|conn| {
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .map_err(|error| store::failed("checkpoint", error))
    })?;
    lock(&inner.state).floor = seq;
    Ok(())
}

fn begin(conn: &mut Connection) -> io::Result<Transaction<'_>> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| store::failed("begin", error))
}

fn capture(tx: &Transaction<'_>, statements: &[SqlStatement]) -> io::Result<Vec<u8>> {
    let mut session = Session::new(tx).map_err(|error| store::failed("session", error))?;
    for table in schema::user_tables(tx)? {
        session
            .attach(Some(table.as_str()))
            .map_err(|error| store::failed("attach", error))?;
    }
    for statement in statements {
        execute(tx, statement)?;
    }
    let mut bytes = Vec::new();
    session
        .changeset_strm(&mut bytes)
        .map_err(|error| store::failed("changeset", error))?;
    Ok(bytes)
}

fn execute(conn: &Connection, statement: &SqlStatement) -> io::Result<()> {
    let values = value::to_values(&statement.params);
    let mut prepared = conn
        .prepare(&statement.sql)
        .map_err(|error| store::failed("prepare", error))?;
    let mut rows = prepared
        .query(params_from_iter(values.iter()))
        .map_err(|error| store::failed("execute", error))?;
    while rows
        .next()
        .map_err(|error| store::failed("step", error))?
        .is_some()
    {}
    Ok(())
}

/// Invalidation delta: `added`/`updated` carry `(table\0pk, &[])` and
/// `removed` carries `table\0pk`; PK columns use `value::encode_key`.
fn changeset_delta(changeset: &[u8]) -> Delta {
    if changeset.is_empty() {
        return Delta::default();
    }
    delta_from(changeset).unwrap_or_default()
}

fn delta_from(changeset: &[u8]) -> io::Result<Delta> {
    let mut slice: &[u8] = changeset;
    let reader: &mut dyn Read = &mut slice;
    let mut iterator =
        ChangesetIter::start_strm(&reader).map_err(|error| store::failed("delta", error))?;
    let mut delta = Delta::default();
    loop {
        iterator
            .advance()
            .map_err(|error| store::failed("delta", error))?;
        let Some(item) = iterator.get() else {
            break;
        };
        let operation = item.op().map_err(|error| store::failed("delta", error))?;
        let mut key = operation.table_name().as_bytes().to_vec();
        key.push(0);
        let mask = item.pk().map_err(|error| store::failed("delta", error))?;
        for (index, is_key) in mask.iter().enumerate() {
            if *is_key == 0 {
                continue;
            }
            key.extend_from_slice(&pk_bytes(item, index, operation.code())?);
        }
        match operation.code() {
            Action::SQLITE_INSERT => delta.added.push((key, Vec::new())),
            Action::SQLITE_UPDATE => delta.updated.push((key, Vec::new())),
            Action::SQLITE_DELETE => delta.removed.push(key),
            _ => {}
        }
    }
    Ok(delta)
}

fn pk_bytes(
    item: &rusqlite::session::ChangesetItem,
    index: usize,
    code: Action,
) -> io::Result<Vec<u8>> {
    let value = if code == Action::SQLITE_INSERT {
        item.new_value(index)
    } else {
        item.old_value(index)
    };
    match value {
        Ok(ValueRef::Null) | Err(_) => Ok(vec![0]),
        Ok(value) => Ok(value::encode_key(&value::from_ref(value)?)),
    }
}

fn next(inner: &CellInner) -> io::Result<(u64, u64)> {
    let state = lock(&inner.state);
    check_evicted(&state)?;
    let seq = state
        .seq
        .checked_add(1)
        .ok_or_else(|| io::Error::other("rt-cells: sequence counter overflow"))?;
    let cv = state
        .cv
        .checked_add(1)
        .ok_or_else(|| io::Error::other("rt-cells: sequence counter overflow"))?;
    Ok((seq, cv))
}

fn finish(inner: &CellInner, seq: u64, cv: u64, delta: Delta) -> Commit {
    let mut state = lock(&inner.state);
    state.seq = seq;
    state.cv = cv;
    state.inflight.clear();
    state.push_history(Commit {
        seq,
        cv,
        delta: delta.clone(),
    });
    drop(state);
    bump_wake(inner);
    Commit { seq, cv, delta }
}
