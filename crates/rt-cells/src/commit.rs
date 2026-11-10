use std::collections::BTreeMap;
use std::io;

use crate::cell::{bump_wake, check_evicted, lock, CellInner};
use crate::record;
use crate::state::{self, Commit, Delta};
use crate::store::{self, LOG};

pub(crate) fn run(
    inner: &CellInner,
    pending: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
) -> io::Result<Commit> {
    match execute(inner, pending.clone()) {
        Ok(commit) => Ok(commit),
        Err(error) => {
            restore(inner, pending);
            Err(error)
        }
    }
}

fn execute(inner: &CellInner, pending: BTreeMap<Vec<u8>, Option<Vec<u8>>>) -> io::Result<Commit> {
    if inner.dir.is_some() {
        rotate_if_due(inner)?;
    }
    let (seq, cv) = next(inner)?;
    let body = encode(seq, cv, &pending)?;
    {
        let mut state = lock(&inner.state);
        check_evicted(&state)?;
        state.inflight = pending.clone();
    }
    let delta = inner
        .store()?
        .write(|txn| write(txn, seq, cv, &pending, &body))?;
    let commit = finish(inner, seq, cv, delta);
    bump_wake(inner);
    Ok(commit)
}

fn next(inner: &CellInner) -> io::Result<(u64, u64)> {
    let state = lock(&inner.state);
    check_evicted(&state)?;
    let seq = state.seq.checked_add(1).ok_or_else(overflow)?;
    let cv = state.cv.checked_add(1).ok_or_else(overflow)?;
    Ok((seq, cv))
}

fn encode(seq: u64, cv: u64, pending: &BTreeMap<Vec<u8>, Option<Vec<u8>>>) -> io::Result<Vec<u8>> {
    record::encode(
        seq,
        cv,
        pending
            .iter()
            .map(|(key, value)| (key.as_slice(), value.as_deref())),
    )
}

fn write(
    txn: &redb::WriteTransaction,
    seq: u64,
    cv: u64,
    pending: &BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    body: &[u8],
) -> io::Result<Delta> {
    let delta = {
        let mut data = txn
            .open_table(store::DATA)
            .map_err(|error| store::failed("open data", error))?;
        let delta = state::plan(pending, |key| store::table_value(&data, key))?;
        store::apply_pending(&mut data, pending)?;
        delta
    };
    {
        let mut log = txn
            .open_table(LOG)
            .map_err(|error| store::failed("open log", error))?;
        log.insert(seq, body)
            .map_err(|error| store::failed("write log", error))?;
    }
    let meta = store::load_meta_write(txn)?;
    let next = store::Meta {
        seq,
        cv,
        floor: meta.floor,
        bytes: meta.bytes.saturating_add(body.len() as u64),
    };
    store::store_meta(txn, &next)?;
    Ok(delta)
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
    Commit { seq, cv, delta }
}

fn restore(inner: &CellInner, pending: BTreeMap<Vec<u8>, Option<Vec<u8>>>) {
    let mut state = lock(&inner.state);
    state.inflight.clear();
    for (key, op) in pending {
        state.pending.entry(key).or_insert(op);
    }
}

fn rotate_if_due(inner: &CellInner) -> io::Result<()> {
    let seq = {
        let state = lock(&inner.state);
        check_evicted(&state)?;
        state.seq
    };
    let (records, bytes) = inner
        .store()?
        .read(|txn| Ok((store::log_len(txn)?, store::load_meta(txn)?.bytes)))?;
    let due = (inner.rotate_after_records != 0 && records >= inner.rotate_after_records)
        || (inner.rotate_after_bytes != 0 && bytes >= inner.rotate_after_bytes);
    if due {
        prune(inner, seq)?;
    }
    Ok(())
}

pub(crate) fn prune(inner: &CellInner, floor: u64) -> io::Result<()> {
    inner.store()?.write(|txn| {
        let mut log = txn
            .open_table(LOG)
            .map_err(|error| store::failed("open log", error))?;
        log.retain(|seq, _| seq > floor)
            .map_err(|error| store::failed("prune log", error))?;
        let meta = store::load_meta_write(txn)?;
        store::store_meta(
            txn,
            &store::Meta {
                floor,
                bytes: 0,
                ..meta
            },
        )
    })?;
    lock(&inner.state).floor = floor;
    Ok(())
}

fn overflow() -> io::Error {
    io::Error::other("rt-cells: sequence counter overflow")
}
