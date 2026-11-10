use std::collections::{BTreeMap, VecDeque};
use std::io;

use crate::lease::is_reserved;
use crate::options::DEFAULT_HISTORY_LIMIT;
use crate::record::{Decoded, DecodedOp, MAX_KEY_LEN, MAX_PENDING_OPS, MAX_VALUE_LEN};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    pub added: Vec<(Vec<u8>, Vec<u8>)>,
    pub updated: Vec<(Vec<u8>, Vec<u8>)>,
    pub removed: Vec<Vec<u8>>,
}

impl Delta {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && self.removed.is_empty()
    }

    pub(crate) fn retain_prefix(&mut self, prefix: &[u8]) {
        let matches = |key: &[u8]| key.starts_with(prefix);
        self.added.retain(|(key, _)| matches(key));
        self.updated.retain(|(key, _)| matches(key));
        self.removed.retain(|key| matches(key));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub seq: u64,
    pub cv: u64,
    pub delta: Delta,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    pub seq: u64,
    pub cv: u64,
    pub applied: u64,
    pub epoch: u64,
}

pub struct SnapshotExport {
    pub bytes: Vec<u8>,
    pub seq: u64,
    pub cv: u64,
    pub epoch: u64,
}

#[derive(Clone)]
pub(crate) struct CellState {
    pub pending: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    pub inflight: BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    pub seq: u64,
    pub cv: u64,
    pub floor: u64,
    pub evicted: bool,
    pub history: VecDeque<Commit>,
    pub history_limit: usize,
}

impl Default for CellState {
    fn default() -> Self {
        Self {
            pending: BTreeMap::new(),
            inflight: BTreeMap::new(),
            seq: 0,
            cv: 0,
            floor: 0,
            evicted: false,
            history: VecDeque::new(),
            history_limit: DEFAULT_HISTORY_LIMIT,
        }
    }
}

impl CellState {
    pub(crate) fn lookup(&self, key: &[u8]) -> Option<Option<Vec<u8>>> {
        self.pending
            .get(key)
            .or_else(|| self.inflight.get(key))
            .cloned()
    }

    pub(crate) fn overlay(&self) -> BTreeMap<Vec<u8>, Option<Vec<u8>>> {
        let mut out = self.inflight.clone();
        out.extend(
            self.pending
                .iter()
                .map(|(key, op)| (key.clone(), op.clone())),
        );
        out
    }

    pub(crate) fn put(&mut self, key: &[u8], value: &[u8]) -> io::Result<()> {
        check_key(key)?;
        check_len(value.len(), MAX_VALUE_LEN, "value")?;
        self.check_pending(key)?;
        self.pending.insert(key.to_vec(), Some(value.to_vec()));
        Ok(())
    }

    pub(crate) fn delete(&mut self, key: &[u8]) -> io::Result<()> {
        check_key(key)?;
        self.check_pending(key)?;
        self.pending.insert(key.to_vec(), None);
        Ok(())
    }

    fn check_pending(&self, key: &[u8]) -> io::Result<()> {
        if !self.pending.contains_key(key) && self.pending.len() >= MAX_PENDING_OPS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt-cells: pending ops exceed {MAX_PENDING_OPS}"),
            ));
        }
        Ok(())
    }

    pub(crate) fn take_pending(&mut self) -> BTreeMap<Vec<u8>, Option<Vec<u8>>> {
        std::mem::take(&mut self.pending)
    }

    pub(crate) fn push_history(&mut self, commit: Commit) {
        while self.history.len() >= self.history_limit.max(1) {
            self.history.pop_front();
        }
        self.history.push_back(commit);
    }
}

pub(crate) fn plan(
    pending: &BTreeMap<Vec<u8>, Option<Vec<u8>>>,
    mut previous: impl FnMut(&[u8]) -> io::Result<Option<Vec<u8>>>,
) -> io::Result<Delta> {
    let mut delta = Delta::default();
    for (key, op) in pending {
        if is_reserved(key) {
            continue;
        }
        match (previous(key)?, op) {
            (Some(_), None) => delta.removed.push(key.clone()),
            (None, None) => {}
            (None, Some(value)) => delta.added.push((key.clone(), value.clone())),
            (Some(old), Some(value)) if old != *value => {
                delta.updated.push((key.clone(), value.clone()));
            }
            _ => {}
        }
    }
    Ok(delta)
}

pub(crate) fn record_pending(record: &Decoded) -> BTreeMap<Vec<u8>, Option<Vec<u8>>> {
    record
        .ops
        .iter()
        .map(|op| match op {
            DecodedOp::Put(key, value) => (key.clone(), Some(value.clone())),
            DecodedOp::Delete(key) => (key.clone(), None),
        })
        .collect()
}

pub(crate) fn validate_key(key: &[u8]) -> io::Result<()> {
    check_key(key)
}

fn check_key(key: &[u8]) -> io::Result<()> {
    check_len(key.len(), MAX_KEY_LEN, "key")?;
    if is_reserved(key) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt-cells: key is reserved metadata",
        ));
    }
    Ok(())
}

fn check_len(len: usize, max: usize, what: &str) -> io::Result<()> {
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt-cells: {what} exceeds {max} bytes"),
        ));
    }
    Ok(())
}
