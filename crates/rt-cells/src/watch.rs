use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::cell::{bump_wake, check_evicted, lock, Cell};
use crate::state::Commit;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Commit(Commit),
    Gap { from: u64, to: u64, cv: u64 },
}

struct WatchInner {
    cell: Cell,
    prefix: Vec<u8>,
    cursor: Mutex<u64>,
    closed: AtomicBool,
}

#[derive(Clone)]
pub struct Watch {
    inner: Arc<WatchInner>,
}

impl Watch {
    pub(crate) fn new(cell: Cell, prefix: Vec<u8>, cursor: u64) -> Self {
        Self {
            inner: Arc::new(WatchInner {
                cell,
                prefix,
                cursor: Mutex::new(cursor),
                closed: AtomicBool::new(false),
            }),
        }
    }

    pub fn close(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        bump_wake(self.inner.cell.inner());
    }

    pub async fn next(&self, cursor: u64) -> io::Result<Next> {
        let mut wake = self.inner.cell.wake();
        loop {
            if self.inner.closed.load(Ordering::SeqCst) {
                return Err(watch_closed());
            }
            if let Some(next) = self.try_next(cursor)? {
                return Ok(next);
            }
            wake.changed().await.map_err(|_| watch_closed())?;
        }
    }

    pub fn drain(&self) -> io::Result<Vec<Commit>> {
        let start = *lock(&self.inner.cursor);
        let state = lock(&self.inner.cell.inner().state);
        check_evicted(&state)?;
        let mut cursor = start;
        let mut out = Vec::new();
        for record in state.history.iter().filter(|record| record.seq > start) {
            cursor = record.seq;
            let mut delta = record.delta.clone();
            delta.retain_prefix(&self.inner.prefix);
            if !delta.is_empty() {
                out.push(Commit {
                    seq: record.seq,
                    cv: record.cv,
                    delta,
                });
            }
        }
        if cursor < state.seq {
            cursor = state.seq;
        }
        *lock(&self.inner.cursor) = cursor;
        Ok(out)
    }

    fn try_next(&self, cursor: u64) -> io::Result<Option<Next>> {
        let state = lock(&self.inner.cell.inner().state);
        check_evicted(&state)?;
        if let Some(gap) = gap_from(&state.history, cursor, state.seq, state.cv) {
            return Ok(Some(gap));
        }
        for record in state.history.iter().filter(|record| record.seq > cursor) {
            let mut delta = record.delta.clone();
            delta.retain_prefix(&self.inner.prefix);
            if !delta.is_empty() {
                let seq = record.seq;
                let cv = record.cv;
                return Ok(Some(Next::Commit(Commit { seq, cv, delta })));
            }
        }
        Ok(None)
    }
}

fn gap_from(
    history: &std::collections::VecDeque<Commit>,
    cursor: u64,
    seq: u64,
    cv: u64,
) -> Option<Next> {
    let oldest = history.front().map(|record| record.seq);
    match oldest {
        Some(oldest) if cursor.saturating_add(1) < oldest => Some(Next::Gap {
            from: cursor.saturating_add(1),
            to: oldest.saturating_sub(1),
            cv,
        }),
        None if cursor < seq => Some(Next::Gap {
            from: cursor.saturating_add(1),
            to: seq,
            cv,
        }),
        _ => None,
    }
}

fn watch_closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "rt-cells: watch has been closed")
}
