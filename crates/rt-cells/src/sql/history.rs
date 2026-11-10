use std::io;

use crate::cell::CellInner;
use crate::history::{History, HistoryCommit};
use crate::sql::replicate;
use crate::sql::Store;

pub(crate) fn history(
    inner: &CellInner,
    store: &Store,
    from: u64,
    limit: usize,
) -> io::Result<History> {
    let segment = replicate::export(inner, store, from)?;
    let commits = segment
        .records()
        .iter()
        .filter(|record| record.seq > from)
        .take(limit)
        .map(|record| HistoryCommit {
            seq: record.seq,
            cv: record.cv,
            ops: Vec::new(),
        })
        .collect();
    let meta = store.meta()?;
    Ok(History {
        commits,
        floor: meta.floor,
        seq: meta.seq,
    })
}
