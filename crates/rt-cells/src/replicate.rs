use std::io;

use redb::ReadableTable;

use crate::cell::{bump_wake, check_evicted, lock, CellInner, EngineState};
use crate::lease::{LeaseRecord, LeaseState, LEASE_KEY};
use crate::record::{self, Decoded, DecodedOp};
use crate::segment::Segment;
use crate::state::{self, Applied, CellState, Commit, Delta, SnapshotExport};
use crate::store::{self, DATA, LOG};

pub(crate) fn export(inner: &CellInner, from_seq: u64) -> io::Result<Segment> {
    match &inner.engine {
        EngineState::Kv(_) => export_kv(inner, from_seq),
        #[cfg(feature = "sqlite")]
        EngineState::Sql(store) => crate::sql::export(inner, store, from_seq),
    }
}

fn export_kv(inner: &CellInner, from_seq: u64) -> io::Result<Segment> {
    let (seq, cv, floor) = counters(inner)?;
    let epoch = lock(&inner.lease).epoch();
    let records = if from_seq >= seq {
        Vec::new()
    } else {
        inner.store()?.read(|txn| read_log(txn, from_seq, seq))?
    };
    Ok(Segment::new(
        from_seq,
        seq,
        cv,
        epoch,
        from_seq < floor,
        records,
    ))
}

fn read_log(txn: &redb::ReadTransaction, from_seq: u64, seq: u64) -> io::Result<Vec<Decoded>> {
    let log = txn
        .open_table(LOG)
        .map_err(|error| store::failed("open log", error))?;
    let mut out = Vec::new();
    let entries = log
        .range(from_seq.saturating_add(1)..=seq)
        .map_err(|error| store::failed("export log", error))?;
    for entry in entries {
        let (_, body) = entry.map_err(|error| store::failed("export log", error))?;
        out.push(record::decode(body.value())?);
    }
    Ok(out)
}

pub(crate) fn export_snapshot(inner: &CellInner) -> io::Result<SnapshotExport> {
    match &inner.engine {
        EngineState::Kv(_) => export_snapshot_kv(inner),
        #[cfg(feature = "sqlite")]
        EngineState::Sql(store) => crate::sql::export_snapshot(inner, store),
    }
}

fn export_snapshot_kv(inner: &CellInner) -> io::Result<SnapshotExport> {
    let (seq, cv, _) = counters(inner)?;
    let entries = inner.store()?.read(store::scan_all)?;
    let epoch = entries
        .get(LEASE_KEY)
        .map(|bytes| LeaseRecord::decode(bytes))
        .transpose()?
        .map_or(0, |record| record.epoch);
    let snapshot = crate::snapshot::Snapshot { seq, cv, entries };
    Ok(SnapshotExport {
        bytes: crate::snapshot::encode(&snapshot)?,
        seq,
        cv,
        epoch,
    })
}

pub(crate) fn apply_snapshot(
    inner: &CellInner,
    bytes: &[u8],
    expect_seq: Option<u64>,
) -> io::Result<Applied> {
    match &inner.engine {
        EngineState::Kv(_) => apply_snapshot_kv(inner, bytes, expect_seq),
        #[cfg(feature = "sqlite")]
        EngineState::Sql(store) => crate::sql::apply_snapshot(inner, store, bytes, expect_seq),
    }
}

pub(crate) fn seq_conflict(current: u64, expected: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt-cells: cell seq moved from {expected} to {current}; rewrite conflict"),
    )
}

fn apply_snapshot_kv(
    inner: &CellInner,
    bytes: &[u8],
    expect_seq: Option<u64>,
) -> io::Result<Applied> {
    let snapshot = crate::snapshot::decode(bytes)?;
    let mut lease = lock(&inner.lease);
    let _serial = lock(&inner.commit_lock);
    let mut state = lock(&inner.state);
    check_evicted(&state)?;
    if let Some(expected) = expect_seq {
        if state.seq != expected {
            return Err(seq_conflict(state.seq, expected));
        }
    }
    let quarantined = lock(&inner.quarantine).is_some();
    if !quarantined && snapshot.seq < state.seq {
        return Err(stale_snapshot(state.seq, snapshot.seq));
    }
    let snapshot_lease = snapshot
        .entries
        .get(LEASE_KEY)
        .map(|bytes| LeaseRecord::decode(bytes))
        .transpose()?;
    let incoming_epoch = snapshot_lease.as_ref().map_or(0, |record| record.epoch);
    if !quarantined && incoming_epoch < lease.epoch() {
        return Err(stale_snapshot_epoch(lease.epoch(), incoming_epoch));
    }
    let mut next_lease = lease.clone();
    next_lease.restore(snapshot_lease.as_ref())?;
    let epoch = next_lease.epoch();
    inner.store()?.write(|txn| write_snapshot(txn, &snapshot))?;
    state.seq = snapshot.seq;
    state.cv = snapshot.cv;
    state.floor = snapshot.seq;
    state.pending.clear();
    state.inflight.clear();
    state.history.clear();
    *lease = next_lease;
    drop(state);
    drop(lease);
    *lock(&inner.quarantine) = None;
    bump_wake(inner);
    Ok(Applied {
        seq: snapshot.seq,
        cv: snapshot.cv,
        applied: 0,
        epoch,
    })
}

fn write_snapshot(
    txn: &redb::WriteTransaction,
    snapshot: &crate::snapshot::Snapshot,
) -> io::Result<()> {
    {
        let mut data = txn
            .open_table(DATA)
            .map_err(|error| store::failed("open data", error))?;
        data.retain(|_, _| false)
            .map_err(|error| store::failed("clear data", error))?;
        for (key, value) in &snapshot.entries {
            store::insert(&mut data, key, value)?;
        }
    }
    clear_log(txn)?;
    store::store_meta(
        txn,
        &store::Meta {
            seq: snapshot.seq,
            cv: snapshot.cv,
            floor: snapshot.seq,
            bytes: 0,
        },
    )
}

pub(crate) fn apply_segment(inner: &CellInner, segment: &Segment) -> io::Result<Applied> {
    match &inner.engine {
        EngineState::Kv(_) => apply_segment_kv(inner, segment),
        #[cfg(feature = "sqlite")]
        EngineState::Sql(store) => crate::sql::apply_segment(inner, store, segment),
    }
}

fn apply_segment_kv(inner: &CellInner, segment: &Segment) -> io::Result<Applied> {
    let mut lease = lock(&inner.lease);
    let _serial = lock(&inner.commit_lock);
    let mut state = lock(&inner.state);
    check_evicted(&state)?;
    if segment.seq() > state.seq && segment.epoch() < lease.epoch() {
        return Err(resync(state.seq, segment.epoch()));
    }
    let (applied, seq, cv, next_lease) = validate(&state, &lease, segment)?;
    if applied.is_empty() {
        return Ok(Applied {
            seq: state.seq,
            cv: state.cv,
            applied: 0,
            epoch: lease.epoch(),
        });
    }
    let commits = inner.store()?.write(|txn| write_records(txn, &applied))?;
    state.seq = seq;
    state.cv = cv;
    for (seq, cv, delta) in commits {
        state.push_history(Commit { seq, cv, delta });
    }
    *lease = next_lease;
    let epoch = lease.epoch();
    drop(state);
    drop(lease);
    bump_wake(inner);
    Ok(Applied {
        seq,
        cv,
        applied: applied.len() as u64,
        epoch,
    })
}

fn validate(
    state: &CellState,
    lease: &LeaseState,
    segment: &Segment,
) -> io::Result<(Vec<Decoded>, u64, u64, LeaseState)> {
    let mut next_lease = lease.clone();
    let mut applied = Vec::new();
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
        apply_lease(&mut next_lease, record, lease.epoch(), state.seq)?;
        expected = record.seq;
        seq = record.seq;
        cv = record.cv;
        applied.push(record.clone());
    }
    Ok((applied, seq, cv, next_lease))
}

fn apply_lease(
    lease: &mut LeaseState,
    record: &Decoded,
    local_epoch: u64,
    local_seq: u64,
) -> io::Result<()> {
    for op in &record.ops {
        if let DecodedOp::Put(key, value) = op {
            if key.as_slice() == LEASE_KEY {
                let lease_record = LeaseRecord::decode(value)?;
                if lease_record.epoch < local_epoch {
                    return Err(resync(local_seq, lease_record.epoch));
                }
                lease.apply_record(&lease_record)?;
            }
        }
    }
    Ok(())
}

fn write_records(
    txn: &redb::WriteTransaction,
    applied: &[Decoded],
) -> io::Result<Vec<(u64, u64, Delta)>> {
    let mut commits = Vec::with_capacity(applied.len());
    let mut bytes = 0u64;
    {
        let mut data = txn
            .open_table(DATA)
            .map_err(|error| store::failed("open data", error))?;
        let mut log = txn
            .open_table(LOG)
            .map_err(|error| store::failed("open log", error))?;
        for record in applied {
            let pending = state::record_pending(record);
            let delta = state::plan(&pending, |key| store::table_value(&data, key))?;
            store::apply_pending(&mut data, &pending)?;
            let body = record::encode_decoded(record)?;
            log.insert(record.seq, body.as_slice())
                .map_err(|error| store::failed("write log", error))?;
            bytes = bytes.saturating_add(body.len() as u64);
            commits.push((record.seq, record.cv, delta));
        }
    }
    let (seq, cv) = match commits.last() {
        Some((seq, cv, _)) => (*seq, *cv),
        None => return Ok(commits),
    };
    let meta = store::load_meta_write(txn)?;
    store::store_meta(
        txn,
        &store::Meta {
            seq,
            cv,
            bytes: meta.bytes.saturating_add(bytes),
            ..meta
        },
    )?;
    Ok(commits)
}

fn clear_log(txn: &redb::WriteTransaction) -> io::Result<()> {
    let mut log = txn
        .open_table(LOG)
        .map_err(|error| store::failed("open log", error))?;
    log.retain(|_, _| false)
        .map_err(|error| store::failed("clear log", error))
}

pub(crate) fn write_lease(inner: &CellInner, bytes: &[u8]) -> io::Result<()> {
    match &inner.engine {
        EngineState::Kv(_) => write_lease_kv(inner, bytes),
        #[cfg(feature = "sqlite")]
        EngineState::Sql(store) => crate::sql::write_lease(inner, store, bytes),
    }
}

fn write_lease_kv(inner: &CellInner, bytes: &[u8]) -> io::Result<()> {
    inner.store()?.write(|txn| {
        let mut data = txn
            .open_table(DATA)
            .map_err(|error| store::failed("open data", error))?;
        store::insert(&mut data, LEASE_KEY, bytes)
    })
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
