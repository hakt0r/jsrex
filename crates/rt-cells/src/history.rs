use std::io;

use crate::cell::{CellInner, EngineState};
use crate::lease::is_reserved;
use crate::record::{self, DecodedOp};
use crate::store::{self, Store};

const MAX_HISTORY: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryOp {
    pub key: Vec<u8>,
    pub size: Option<u64>,
    pub deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryCommit {
    pub seq: u64,
    pub cv: u64,
    pub ops: Vec<HistoryOp>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub commits: Vec<HistoryCommit>,
    pub floor: u64,
    pub seq: u64,
}

pub(crate) fn read(inner: &CellInner, from: u64, limit: usize) -> io::Result<History> {
    let limit = limit.clamp(1, MAX_HISTORY);
    match &inner.engine {
        EngineState::Kv(store) => kv(store, from, limit),
        #[cfg(feature = "sqlite")]
        EngineState::Sql(store) => crate::sql::history(inner, store, from, limit),
    }
}

fn kv(store: &Store, from: u64, limit: usize) -> io::Result<History> {
    store.read(|txn| {
        let meta = store::load_meta(txn)?;
        let commits = store::log_records(txn, from, limit)?
            .iter()
            .map(|(_, body)| commit(body))
            .collect::<io::Result<Vec<_>>>()?;
        Ok(History {
            commits,
            floor: meta.floor,
            seq: meta.seq,
        })
    })
}

fn commit(body: &[u8]) -> io::Result<HistoryCommit> {
    let record = record::decode(body)?;
    Ok(HistoryCommit {
        seq: record.seq,
        cv: record.cv,
        ops: record.ops.into_iter().filter_map(op).collect(),
    })
}

fn op(op: DecodedOp) -> Option<HistoryOp> {
    match op {
        DecodedOp::Put(key, value) => (!is_reserved(&key)).then(|| HistoryOp {
            key,
            size: Some(value.len() as u64),
            deleted: false,
        }),
        DecodedOp::Delete(key) => (!is_reserved(&key)).then(|| HistoryOp {
            key,
            size: None,
            deleted: true,
        }),
    }
}
