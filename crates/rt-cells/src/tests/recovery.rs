use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{root, unique};
use crate::options::OpenOptions;
use crate::{open, LeaseRecord};

const SNAPSHOT_HEADER_LEN: usize = 8 + 4 + 8 + 4;

#[test]
fn a_truncated_snapshot_is_rejected_and_leaves_state_untouched() {
    let source = open(unique("truncated-snapshot-source"), OpenOptions::memory()).unwrap();
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();
    let snapshot = source.export_snapshot().unwrap();

    let target = open(unique("truncated-snapshot-target"), OpenOptions::memory()).unwrap();
    target.put(b"local", b"value").unwrap();
    target.commit().unwrap();
    let before = state_of(&target);

    let len = snapshot.bytes.len();
    for cut in [0, 1, 8, 20, SNAPSHOT_HEADER_LEN, len / 2, len - 1] {
        let error = target.apply_snapshot(&snapshot.bytes[..cut]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(state_of(&target), before);
    }
}

#[test]
fn a_corrupt_snapshot_body_is_rejected() {
    let source = open(unique("corrupt-snapshot-source"), OpenOptions::memory()).unwrap();
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();
    let snapshot = source.export_snapshot().unwrap();

    let target = open(unique("corrupt-snapshot-target"), OpenOptions::memory()).unwrap();
    target.put(b"local", b"value").unwrap();
    target.commit().unwrap();
    let before = state_of(&target);

    let mut bytes = snapshot.bytes.clone();
    let middle = SNAPSHOT_HEADER_LEN + (bytes.len() - SNAPSHOT_HEADER_LEN) / 2;
    bytes[middle] ^= 0xFF;

    let error = target.apply_snapshot(&bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(!error.to_string().is_empty());
    assert_eq!(state_of(&target), before);
}

#[test]
fn a_stale_sender_data_only_segment_is_refused() {
    let ttl = Duration::from_secs(60);
    let source = open(unique("stale-segment-source"), OpenOptions::memory()).unwrap();
    let lease = source.lease("owner-a", ttl).unwrap();
    source.commit().unwrap();
    let base = source.seq();

    source.put(b"k", b"v").unwrap();
    source.commit().unwrap();
    let segment = source.export(base).unwrap();
    assert_eq!(segment.len(), 1);
    assert_eq!(segment.epoch(), lease.epoch);

    let target = open(unique("stale-segment-target"), OpenOptions::memory()).unwrap();
    let record = LeaseRecord::grant("owner-b", lease.epoch + 1, ttl, expires_at(ttl));
    target.apply_lease_record(&record).unwrap();

    let error = target.apply(&segment).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error
        .to_string()
        .starts_with("rt-cells: resync required (local seq"));
}

#[test]
fn a_segment_with_a_future_format_version_is_refused() {
    let source = open(unique("segment-version-source"), OpenOptions::memory()).unwrap();
    source.put(b"k", b"v").unwrap();
    source.commit().unwrap();
    let segment = source.export(0).unwrap();

    let mut bytes = segment.encode().unwrap();
    bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
    let error = crate::Segment::decode(&bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error
        .to_string()
        .contains("unsupported segment format version"));

    assert!(crate::Segment::decode(&segment.encode().unwrap()).is_ok());
}

#[test]
fn a_corrupt_redb_file_never_panics_on_open() {
    let id = unique("corrupt-redb");
    let state = root("corrupt-redb");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.evict().unwrap();

    let file = id.dir(&state).join("cell.redb");
    std::fs::write(&file, [0xA5u8; 4096]).unwrap();

    assert!(reopens_without_panicking(id, &state));
}

#[test]
fn quarantine_then_snapshot_restores_the_peer_epoch() {
    let source = open(unique("restore-epoch-source"), OpenOptions::memory()).unwrap();
    let lease = source.lease("owner-a", Duration::from_secs(60)).unwrap();
    source.put(b"k", b"v").unwrap();
    source.put(b"story:a", b"1").unwrap();
    source.commit().unwrap();
    let snapshot = source.export_snapshot().unwrap();
    let expected = source.scan(b"").unwrap();

    let target = open(unique("restore-epoch-target"), OpenOptions::memory()).unwrap();
    let target_lease = target.lease("owner-b", Duration::from_secs(60)).unwrap();
    assert_eq!(target_lease.epoch, lease.epoch);
    for value in [b"x", b"y", b"z"] {
        target.put(b"diverge", value).unwrap();
        target.commit().unwrap();
    }

    target.quarantine(target.seq()).unwrap();
    target.apply_snapshot(&snapshot.bytes).unwrap();

    assert_eq!((target.seq(), target.cv()), (snapshot.seq, snapshot.cv));
    assert_eq!(target.quarantined(), None);
    assert_eq!(target.scan(b"").unwrap(), expected);
    assert_eq!(target.epoch(), 1);
}

fn state_of(cell: &crate::Cell) -> (u64, u64, Vec<(Vec<u8>, Vec<u8>)>) {
    (cell.seq(), cell.cv(), cell.scan(b"").unwrap())
}

fn reopens_without_panicking(id: crate::CellId, state: &Path) -> bool {
    match open(id, OpenOptions::at(state)) {
        Ok(cell) => {
            let _ = cell.get(b"k");
            let _ = cell.scan(b"");
            true
        }
        Err(error) => !error.to_string().is_empty(),
    }
}

fn expires_at(ttl: Duration) -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + ttl.as_millis() as u64
}
