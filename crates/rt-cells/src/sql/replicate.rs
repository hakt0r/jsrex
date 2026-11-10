use std::io::{self, Read};
use std::sync::{Arc, Mutex};

use rusqlite::session::ConflictAction;
use rusqlite::{Transaction, TransactionBehavior};

use crate::cell::{bump_wake, check_evicted, lock, CellInner};
use crate::lease::{LeaseRecord, LeaseState};
use crate::segment::Segment;
use crate::sql::record::{self, invalid, KIND_CHANGESET, KIND_LEASE, KIND_MIGRATION};
use crate::sql::schema::{self, Meta};
use crate::sql::snapshot;
use crate::sql::{store, Store};
use crate::state::{Applied, CellState, SnapshotExport};

struct Entry {
    seq: u64,
    cv: u64,
    kind: u8,
    payload: Vec<u8>,
}

pub(crate) fn export(inner: &CellInner, store: &Store, from_seq: u64) -> io::Result<Segment> {
    let (seq, cv, floor) = counters(inner)?;
    let epoch = lock(&inner.lease).epoch();
    let rows = if from_seq >= seq {
        Vec::new()
    } else {
        store.read(|conn| schema::log_rows(conn, from_seq, seq))?
    };
    let mut records = Vec::with_capacity(rows.len());
    for row in &rows {
        let (row_cv, payload) = record::log_parts(&row.body)?;
        records.push(record::wire_record(row.seq, row_cv, row.kind, payload));
    }
    Ok(Segment::new(
        from_seq,
        seq,
        cv,
        epoch,
        from_seq < floor,
        records,
    ))
}

pub(crate) fn apply_segment(
    inner: &CellInner,
    store: &Store,
    segment: &Segment,
) -> io::Result<Applied> {
    let mut lease = lock(&inner.lease);
    let _serial = lock(&inner.commit_lock);
    let mut state = lock(&inner.state);
    check_evicted(&state)?;
    if segment.seq() > state.seq && segment.epoch() < lease.epoch() {
        return Err(resync(state.seq, segment.epoch()));
    }
    let (entries, seq, cv, next_lease) = validate(&state, &lease, segment)?;
    if entries.is_empty() {
        return Ok(Applied {
            seq: state.seq,
            cv: state.cv,
            applied: 0,
            epoch: lease.epoch(),
        });
    }
    let mut version = store.read(schema::read_schema)?;
    store.write(|conn| {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| store::failed("apply begin", error))?;
        for entry in &entries {
            apply_entry(&tx, entry, &mut version)?;
        }
        schema::write_meta(
            &tx,
            &Meta {
                seq,
                cv,
                floor: state.floor,
                schema: version,
            },
        )?;
        tx.commit()
            .map_err(|error| store::failed("apply commit", error))
    })?;
    state.seq = seq;
    state.cv = cv;
    *lease = next_lease;
    let epoch = lease.epoch();
    drop(state);
    drop(lease);
    bump_wake(inner);
    Ok(Applied {
        seq,
        cv,
        applied: entries.len() as u64,
        epoch,
    })
}

pub(crate) fn export_snapshot(inner: &CellInner, store: &Store) -> io::Result<SnapshotExport> {
    let (seq, cv, floor) = counters(inner)?;
    let (lease, image) = store.read(|conn| {
        let lease = schema::read_lease(conn)?;
        let image = snapshot::export_image(conn, inner.dir.as_deref())?;
        Ok((lease, image))
    })?;
    let epoch = lease
        .as_deref()
        .map(LeaseRecord::decode)
        .transpose()?
        .map_or(0, |record| record.epoch);
    let bytes = snapshot::encode(&snapshot::Snapshot {
        seq,
        cv,
        floor,
        epoch,
        lease,
        image,
    })?;
    Ok(SnapshotExport {
        bytes,
        seq,
        cv,
        epoch,
    })
}

pub(crate) fn apply_snapshot(
    inner: &CellInner,
    store: &Store,
    bytes: &[u8],
    expect_seq: Option<u64>,
) -> io::Result<Applied> {
    let decoded = snapshot::decode(bytes)?;
    let mut lease = lock(&inner.lease);
    let _serial = lock(&inner.commit_lock);
    let mut state = lock(&inner.state);
    check_evicted(&state)?;
    if let Some(expected) = expect_seq {
        if state.seq != expected {
            return Err(crate::replicate::seq_conflict(state.seq, expected));
        }
    }
    let quarantined = lock(&inner.quarantine).is_some();
    if !quarantined && decoded.seq < state.seq {
        return Err(stale_snapshot(state.seq, decoded.seq));
    }
    let incoming = decoded
        .lease
        .as_deref()
        .map(LeaseRecord::decode)
        .transpose()?;
    let incoming_epoch = incoming.as_ref().map_or(0, |record| record.epoch);
    if !quarantined && incoming_epoch < lease.epoch() {
        return Err(stale_snapshot_epoch(lease.epoch(), incoming_epoch));
    }
    let mut next_lease = lease.clone();
    next_lease.restore(incoming.as_ref())?;
    let epoch = next_lease.epoch();
    let meta = Meta {
        seq: decoded.seq,
        cv: decoded.cv,
        floor: decoded.seq,
        schema: 0,
    };
    store.write(|conn| {
        snapshot::restore(
            conn,
            &decoded.image,
            decoded.lease.as_deref(),
            &meta,
            inner.dir.as_deref(),
        )
    })?;
    state.seq = decoded.seq;
    state.cv = decoded.cv;
    state.floor = decoded.seq;
    state.pending.clear();
    state.inflight.clear();
    state.history.clear();
    *lease = next_lease;
    drop(state);
    drop(lease);
    *lock(&inner.quarantine) = None;
    bump_wake(inner);
    Ok(Applied {
        seq: decoded.seq,
        cv: decoded.cv,
        applied: 0,
        epoch,
    })
}

pub(crate) fn write_lease(_inner: &CellInner, store: &Store, bytes: &[u8]) -> io::Result<()> {
    store.write(|conn| schema::write_lease(conn, bytes))
}

fn validate(
    state: &CellState,
    lease: &LeaseState,
    segment: &Segment,
) -> io::Result<(Vec<Entry>, u64, u64, LeaseState)> {
    let mut next_lease = lease.clone();
    let mut entries = Vec::new();
    let mut expected = state.seq;
    let mut seq = state.seq;
    let mut cv = state.cv;
    for record in segment.records() {
        if record.seq <= state.seq {
            continue;
        }
        let wanted = expected.checked_add(1).ok_or_else(overflow)?;
        if record.seq != wanted {
            return Err(gap(expected, record.seq));
        }
        let (kind, wire_cv, payload) = record::wire_parts(record)?;
        match kind {
            KIND_LEASE => {
                let lease_record = LeaseRecord::decode(payload)?;
                if lease_record.epoch < lease.epoch() {
                    return Err(resync(state.seq, lease_record.epoch));
                }
                next_lease.apply_record(&lease_record)?;
            }
            KIND_CHANGESET | KIND_MIGRATION => {}
            _ => return Err(invalid("unknown sql record kind")),
        }
        entries.push(Entry {
            seq: record.seq,
            cv: wire_cv,
            kind,
            payload: payload.to_vec(),
        });
        expected = record.seq;
        seq = record.seq;
        cv = wire_cv;
    }
    Ok((entries, seq, cv, next_lease))
}

fn apply_entry(tx: &Transaction<'_>, entry: &Entry, version: &mut u32) -> io::Result<()> {
    match entry.kind {
        KIND_CHANGESET => apply_changeset(tx, &entry.payload)?,
        KIND_MIGRATION => {
            let (next, sql) = record::decode_migration(&entry.payload)?;
            tx.execute_batch(sql)
                .map_err(|error| store::failed("migration", error))?;
            schema::write_user_version(tx, next)?;
            *version = next;
        }
        KIND_LEASE => schema::write_lease(tx, &entry.payload)?,
        _ => return Err(invalid("unknown sql record kind")),
    }
    schema::append_log(
        tx,
        entry.seq,
        entry.kind,
        &record::log_body(entry.cv, &entry.payload),
    )
}

fn apply_changeset(tx: &Transaction<'_>, bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let conflict: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&conflict);
    let mut slice: &[u8] = bytes;
    let mut reader: &mut dyn Read = &mut slice;
    let result = tx.apply_strm(&mut reader, None::<fn(&str) -> bool>, move |kind, _item| {
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(format!("{kind:?}"));
        }
        ConflictAction::SQLITE_CHANGESET_ABORT
    });
    match result {
        Ok(()) => Ok(()),
        Err(error) => {
            let class = conflict
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
                .unwrap_or_default();
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("rt-cells: sql changeset conflict ({class}): {error}"),
            ))
        }
    }
}

fn counters(inner: &CellInner) -> io::Result<(u64, u64, u64)> {
    let state = lock(&inner.state);
    check_evicted(&state)?;
    Ok((state.seq, state.cv, state.floor))
}

fn stale_snapshot(local: u64, incoming: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("rt-cells: stale snapshot (local seq {local}, incoming seq {incoming})"),
    )
}

fn stale_snapshot_epoch(local: u64, incoming: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "rt-cells: snapshot epoch below floor (local epoch {local}, incoming epoch {incoming})"
        ),
    )
}

fn resync(local_seq: u64, incoming_epoch: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "rt-cells: resync required (local seq {local_seq}, incoming epoch {incoming_epoch})"
        ),
    )
}

fn gap(local: u64, incoming: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("rt-cells: segment gap (local seq {local}, incoming seq {incoming})"),
    )
}

fn overflow() -> io::Error {
    io::Error::other("rt-cells: sequence counter overflow")
}
