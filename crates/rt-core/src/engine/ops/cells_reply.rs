use std::time::Duration;

use deno_core::serde::Serialize;

use rt_cells::{
    Applied, Cell, CellEntry, CellStat, Commit, History, Lease, Purged, Restored, TrashEntry,
    Trashed,
};

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ExportReply {
    #[serde(rename = "fromSeq")]
    pub(super) from_seq: u64,
    pub(super) seq: u64,
    pub(super) cv: u64,
    pub(super) count: u64,
    #[serde(rename = "snapshotRequired")]
    pub(super) snapshot_required: bool,
    pub(super) bytes: BytesReply,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ExportSnapshotReply {
    pub(super) seq: u64,
    pub(super) cv: u64,
    pub(super) epoch: u64,
    pub(super) bytes: BytesReply,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ApplyReply {
    pub(super) seq: u64,
    pub(super) cv: u64,
    pub(super) applied: u64,
    pub(super) epoch: u64,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct CellStatReply {
    pub(super) class: String,
    pub(super) id: String,
    pub(super) engine: &'static str,
    pub(super) dir: Option<String>,
    pub(super) size: u64,
    pub(super) seq: Option<u64>,
    pub(super) cv: Option<u64>,
    pub(super) epoch: Option<u64>,
    #[serde(rename = "openHandles")]
    pub(super) open_handles: u32,
    #[serde(rename = "lockedBy")]
    pub(super) locked_by: Option<u32>,
    pub(super) owner: Option<LeaseReply>,
    pub(super) quarantined: Option<u64>,
    pub(super) poisoned: Option<String>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct CellEntryReply {
    pub(super) class: String,
    pub(super) id: String,
    #[serde(rename = "classDir")]
    pub(super) class_dir: String,
    #[serde(rename = "idDir")]
    pub(super) id_dir: String,
    pub(super) engine: &'static str,
    pub(super) dir: String,
    pub(super) size: u64,
    pub(super) modified: u64,
    pub(super) seq: Option<u64>,
    pub(super) cv: Option<u64>,
    pub(super) epoch: Option<u64>,
    #[serde(rename = "openHandles")]
    pub(super) open_handles: u32,
    #[serde(rename = "lockedBy")]
    pub(super) locked_by: Option<u32>,
    pub(super) owner: Option<LeaseReply>,
    pub(super) quarantined: Option<u64>,
    pub(super) poisoned: Option<String>,
    pub(super) legacy: bool,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct PurgeReply {
    pub(super) purged: Vec<TrashEntryReply>,
    pub(super) bytes: u64,
    pub(super) kept: usize,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ScanPageReply {
    pub(super) rows: Vec<(BytesReply, BytesReply)>,
    pub(super) next: Option<BytesReply>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct OpenReply {
    pub(crate) handle: u32,
    pub(super) seq: u64,
    pub(super) cv: u64,
    pub(super) epoch: u64,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct LeaseReply {
    pub(super) owner: String,
    pub(super) epoch: u64,
    pub(super) ttl: u64,
    pub(super) expires_in: u64,
    #[serde(rename = "expiresAt")]
    pub(super) expires_at: u64,
    pub(super) seq: u64,
    pub(super) cv: u64,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct CountersReply {
    pub(super) seq: u64,
    pub(super) cv: u64,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct NextReply {
    pub(super) cursor: u64,
    pub(super) cv: u64,
    pub(super) delta: Option<CommitReply>,
    pub(super) gap: Option<GapReply>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct GapReply {
    pub(super) from: u64,
    pub(super) to: u64,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct CommitReply {
    pub(super) seq: u64,
    pub(super) cv: u64,
    pub(super) added: Vec<(BytesReply, BytesReply)>,
    pub(super) updated: Vec<(BytesReply, BytesReply)>,
    pub(super) removed: Vec<BytesReply>,
}

pub(crate) struct BytesReply(pub(crate) Vec<u8>);

impl Serialize for BytesReply {
    fn serialize<S: deno_core::serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(&self.0)
    }
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TrashReply {
    pub(super) token: String,
    pub(super) class: String,
    pub(super) id: String,
    pub(super) at: u64,
    pub(super) dir: String,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct RestoreReply {
    pub(super) class: String,
    pub(super) id: String,
    pub(super) dir: String,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TrashEntryReply {
    pub(super) token: String,
    pub(super) class: String,
    pub(super) id: String,
    pub(super) at: u64,
    pub(super) size: u64,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HistoryReply {
    pub(super) commits: Vec<HistoryCommitReply>,
    pub(super) floor: u64,
    pub(super) seq: u64,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HistoryCommitReply {
    pub(super) seq: u64,
    pub(super) cv: u64,
    pub(super) ops: Vec<HistoryOpReply>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HistoryOpReply {
    pub(super) key: BytesReply,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deleted: Option<bool>,
}

impl From<Trashed> for TrashReply {
    fn from(trashed: Trashed) -> Self {
        Self {
            token: trashed.token,
            class: trashed.class,
            id: trashed.id,
            at: trashed.at,
            dir: trashed.dir.to_string_lossy().into_owned(),
        }
    }
}

impl From<Restored> for RestoreReply {
    fn from(restored: Restored) -> Self {
        Self {
            class: restored.class,
            id: restored.id,
            dir: restored.dir.to_string_lossy().into_owned(),
        }
    }
}

impl From<TrashEntry> for TrashEntryReply {
    fn from(entry: TrashEntry) -> Self {
        Self {
            token: entry.token,
            class: entry.class,
            id: entry.id,
            at: entry.at,
            size: entry.size,
        }
    }
}

impl From<History> for HistoryReply {
    fn from(history: History) -> Self {
        Self {
            commits: history
                .commits
                .into_iter()
                .map(HistoryCommitReply::from)
                .collect(),
            floor: history.floor,
            seq: history.seq,
        }
    }
}

impl From<rt_cells::HistoryCommit> for HistoryCommitReply {
    fn from(commit: rt_cells::HistoryCommit) -> Self {
        Self {
            seq: commit.seq,
            cv: commit.cv,
            ops: commit.ops.into_iter().map(HistoryOpReply::from).collect(),
        }
    }
}

impl From<rt_cells::HistoryOp> for HistoryOpReply {
    fn from(op: rt_cells::HistoryOp) -> Self {
        Self {
            key: BytesReply(op.key),
            size: op.size,
            deleted: op.deleted.then_some(true),
        }
    }
}

impl From<Applied> for ApplyReply {
    fn from(applied: Applied) -> Self {
        Self {
            seq: applied.seq,
            cv: applied.cv,
            applied: applied.applied,
            epoch: applied.epoch,
        }
    }
}

impl From<Commit> for NextReply {
    fn from(commit: Commit) -> Self {
        let reply = CommitReply::from(commit);
        Self {
            cursor: reply.seq,
            cv: reply.cv,
            delta: Some(reply),
            gap: None,
        }
    }
}

impl From<Commit> for CommitReply {
    fn from(commit: Commit) -> Self {
        let delta = commit.delta;
        Self {
            seq: commit.seq,
            cv: commit.cv,
            added: pairs(delta.added),
            updated: pairs(delta.updated),
            removed: delta.removed.into_iter().map(BytesReply).collect(),
        }
    }
}

impl LeaseReply {
    pub(super) fn new(cell: &Cell, lease: Lease) -> Self {
        Self::from_parts(lease, cell.seq(), cell.cv())
    }

    fn from_parts(lease: Lease, seq: u64, cv: u64) -> Self {
        Self {
            owner: lease.owner,
            epoch: lease.epoch,
            ttl: millis(lease.ttl),
            expires_in: millis(lease.expires_in),
            expires_at: lease.expires_at,
            seq,
            cv,
        }
    }
}

impl From<CellStat> for CellStatReply {
    fn from(stat: CellStat) -> Self {
        let seq = stat.seq.unwrap_or(0);
        let cv = stat.cv.unwrap_or(0);
        Self {
            class: stat.class,
            id: stat.id,
            engine: stat.engine.as_str(),
            dir: stat.dir.map(|dir| dir.to_string_lossy().into_owned()),
            size: stat.size,
            seq: stat.seq,
            cv: stat.cv,
            epoch: stat.epoch,
            open_handles: stat.open_handles,
            locked_by: stat.locked_by,
            owner: stat
                .owner
                .map(|lease| LeaseReply::from_parts(lease, seq, cv)),
            quarantined: stat.quarantined,
            poisoned: stat.poisoned,
        }
    }
}

impl From<CellEntry> for CellEntryReply {
    fn from(entry: CellEntry) -> Self {
        let seq = entry.seq.unwrap_or(0);
        let cv = entry.cv.unwrap_or(0);
        Self {
            class: entry.class,
            id: entry.id,
            class_dir: entry.class_dir,
            id_dir: entry.id_dir,
            engine: entry.engine.as_str(),
            dir: entry.dir.to_string_lossy().into_owned(),
            size: entry.size,
            modified: entry.modified,
            seq: entry.seq,
            cv: entry.cv,
            epoch: entry.epoch,
            open_handles: entry.open_handles,
            locked_by: entry.locked_by,
            owner: entry
                .owner
                .map(|lease| LeaseReply::from_parts(lease, seq, cv)),
            quarantined: entry.quarantined,
            poisoned: entry.poisoned,
            legacy: entry.legacy,
        }
    }
}

impl From<Purged> for PurgeReply {
    fn from(purged: Purged) -> Self {
        Self {
            purged: purged
                .entries
                .into_iter()
                .map(TrashEntryReply::from)
                .collect(),
            bytes: purged.bytes,
            kept: purged.kept,
        }
    }
}

impl CountersReply {
    pub(super) fn new(cell: &Cell) -> Self {
        Self {
            seq: cell.seq(),
            cv: cell.cv(),
        }
    }
}

pub(crate) fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn pairs(values: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<(BytesReply, BytesReply)> {
    values
        .into_iter()
        .map(|(key, value)| (BytesReply(key), BytesReply(value)))
        .collect()
}
