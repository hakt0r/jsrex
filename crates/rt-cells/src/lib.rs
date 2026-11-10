//! Track S — durable cells: a redb database per cell, one delta per commit and
//! a deterministic commit log for replication. Writes are buffered and commit
//! applies them atomically; `watch` exposes the committed delta stream without
//! per-key callbacks.
//!
//! A cell's engine is fixed when it is created: `Engine::Kv` uses `cell.redb`,
//! `Engine::Sql` (cargo feature `sqlite`) uses `cell.sqlite` with the SQL
//! surface in [`SqlStatement`]/[`SqlRows`]. The two engines share leases,
//! fencing, `export`/`apply` and snapshots.
//!
//! redb owns page-level crash safety and fsyncs every committed write
//! transaction (`Durability::Immediate`). Records in the `log` table are our
//! replication wire bytes, keyed by `seq`; the data table holds the live state.

mod cell;
mod commit;
mod crc;
mod dirlock;
mod history;
mod id;
mod lease;
mod legacy;
mod list;
mod load;
mod options;
mod record;
mod registry;
mod replicate;
mod segment;
mod snapshot;
mod sql;
mod stat;
mod state;
mod store;
mod trash;
mod watch;

#[cfg(test)]
mod tests;

pub use cell::Cell;
pub use history::{History, HistoryCommit, HistoryOp};
pub use id::CellId;
pub use lease::{Lease, LeaseKind, LeaseRecord};
pub use list::{list, CellEntry};
pub use options::{Engine, OpenOptions, DEFAULT_HISTORY_LIMIT};
pub use record::{MAX_KEY_LEN, MAX_VALUE_LEN};
pub use registry::{open, Cells};
pub use segment::Segment;
pub use sql::{Migration, SqlRows, SqlStatement, SqlValue};
pub use stat::{stat, CellStat, EngineKind};
pub use state::{Applied, Commit, Delta, SnapshotExport};
pub use trash::{
    destroy, purge, restore, trash, PurgeScope, Purged, Restored, TrashEntry, Trashed,
};
pub use watch::{Next, Watch};
