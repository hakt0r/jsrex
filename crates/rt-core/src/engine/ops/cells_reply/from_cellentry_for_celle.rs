use super::*;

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
    pub(crate) fn new(cell: &Cell) -> Self {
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
