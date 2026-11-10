use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rt_cells::{open, Cell, CellId, LeaseRecord, OpenOptions};

static NEXT: AtomicU64 = AtomicU64::new(0);

#[test]
fn an_exported_segment_applies_to_a_fresh_cell() {
    let source = memory("roundtrip-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();
    source.delete(b"a").unwrap();
    source.commit().unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();

    let segment = source.export(0).unwrap();
    assert_eq!((segment.from_seq(), segment.seq()), (0, source.seq()));
    assert_eq!(segment.len(), 4);

    let target = memory("roundtrip-target");
    let applied = target.apply_segment(&segment.encode().unwrap()).unwrap();

    assert_eq!((applied.seq, applied.cv, applied.applied), (4, 4, 4));
    assert_eq!((target.seq(), target.cv()), (source.seq(), source.cv()));
    assert_eq!(target.scan(b"").unwrap(), source.scan(b"").unwrap());
    assert_eq!(target.epoch(), lease.epoch);
    assert_eq!(target.owner().unwrap().unwrap().owner, "node-a");
}

#[test]
fn only_records_after_the_cursor_are_exported() {
    let source = memory("cursor-source");
    let target = memory("cursor-target");
    for index in 0..2u8 {
        source.put(&[b'k', index], b"v").unwrap();
        source.commit().unwrap();
    }
    target
        .apply_segment(&source.export(0).unwrap().encode().unwrap())
        .unwrap();
    for index in 2..4u8 {
        source.put(&[b'k', index], b"v").unwrap();
        source.commit().unwrap();
    }

    let segment = source.export(target.seq()).unwrap();
    assert_eq!(
        (segment.from_seq(), segment.seq(), segment.len()),
        (2, 4, 2)
    );
    assert_eq!(
        target
            .apply_segment(&segment.encode().unwrap())
            .unwrap()
            .applied,
        2
    );
    assert_eq!(
        target
            .apply_segment(&segment.encode().unwrap())
            .unwrap()
            .applied,
        0
    );
}

#[test]
fn a_gap_is_rejected_without_touching_the_cell() {
    let source = memory("gap-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();

    let target = memory("gap-target");
    let error = target
        .apply_segment(&source.export(1).unwrap().encode().unwrap())
        .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("gap"));
    assert_eq!((target.seq(), target.cv()), (0, 0));
    assert_eq!(target.get(b"b").unwrap(), None);
}

#[test]
fn duplicate_records_are_idempotent() {
    let source = memory("duplicate-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    let bytes = source.export(0).unwrap().encode().unwrap();

    let target = memory("duplicate-target");
    assert_eq!(target.apply_segment(&bytes).unwrap().applied, 1);
    assert_eq!(target.apply_segment(&bytes).unwrap().applied, 0);
    assert_eq!((target.seq(), target.cv()), (1, 1));
    assert_eq!(target.scan(b"").unwrap(), source.scan(b"").unwrap());
}

#[test]
fn a_stale_lease_record_rejects_the_whole_segment() {
    let source = memory("stale-source");
    source.put(b"k", b"v").unwrap();
    source.commit().unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();
    let bytes = source.export(0).unwrap().encode().unwrap();

    let target = memory("stale-target");
    let newer = LeaseRecord::grant(
        "node-b",
        lease.epoch + 1,
        Duration::from_secs(60),
        1_700_000_000_000,
    );
    target.apply_lease_record(&newer).unwrap();

    let error = target.apply_segment(&bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert_eq!(target.seq(), 0);
    assert_eq!(target.get(b"k").unwrap(), None);
    assert_eq!(target.epoch(), lease.epoch + 1);
}

#[test]
fn an_applied_segment_survives_reopen() {
    let source = memory("reopen-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();
    let bytes = source.export(0).unwrap().encode().unwrap();

    let id = unique("reopen-target");
    let root = root("reopen-target");
    let target = open(id.clone(), OpenOptions::at(&root)).unwrap();
    target.apply_segment(&bytes).unwrap();
    target.evict().unwrap();

    let reopened = open(id, OpenOptions::at(&root)).unwrap();
    assert_eq!(reopened.get(b"a").unwrap(), Some(b"1".to_vec()));
    assert_eq!((reopened.seq(), reopened.cv()), (source.seq(), source.cv()));
    assert_eq!(reopened.epoch(), lease.epoch);
    assert_eq!(reopened.owner().unwrap().unwrap().owner, "node-a");
}

#[test]
fn two_cells_converge_after_incremental_segments() {
    let source = memory("converge-source");
    let target = memory("converge-target");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    target
        .apply_segment(&source.export(0).unwrap().encode().unwrap())
        .unwrap();

    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();
    source.lease("node-a", Duration::from_secs(60)).unwrap();
    target
        .apply_segment(&source.export(target.seq()).unwrap().encode().unwrap())
        .unwrap();

    assert_eq!((target.seq(), target.cv()), (source.seq(), source.cv()));
    assert_eq!(target.scan(b"").unwrap(), source.scan(b"").unwrap());
    assert_eq!(target.epoch(), source.epoch());
}

#[test]
fn a_corrupt_segment_checksum_is_rejected() {
    let source = memory("checksum-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    let mut bytes = source.export(0).unwrap().encode().unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xFF;

    let target = memory("checksum-target");
    let error = target.apply_segment(&bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("checksum"));
    assert_eq!(target.seq(), 0);
}

#[test]
fn a_snapshot_round_trips_into_a_fresh_cell() {
    let source = memory("snapshot-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();

    let snapshot = source.export_snapshot().unwrap();
    assert_eq!(
        (snapshot.seq, snapshot.cv, snapshot.epoch),
        (source.seq(), source.cv(), lease.epoch)
    );

    let target = memory("snapshot-target");
    let applied = target.apply_snapshot(&snapshot.bytes).unwrap();
    assert_eq!(
        (applied.seq, applied.cv, applied.epoch),
        (snapshot.seq, snapshot.cv, lease.epoch)
    );
    assert_eq!(target.scan(b"").unwrap(), source.scan(b"").unwrap());
    assert_eq!(target.epoch(), lease.epoch);
    assert_eq!(target.owner().unwrap().unwrap().owner, "node-a");
}

#[test]
fn a_stale_snapshot_is_rejected() {
    let source = memory("stale-snapshot-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    let older = source.export_snapshot().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();
    let newer = source.export_snapshot().unwrap();

    let target = memory("stale-snapshot-target");
    target.apply_snapshot(&newer.bytes).unwrap();
    let error = target.apply_snapshot(&older.bytes).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("stale snapshot"));
    assert_eq!((target.seq(), target.cv()), (newer.seq, newer.cv));
    assert_eq!(target.get(b"b").unwrap(), Some(b"2".to_vec()));
}

#[test]
fn a_snapshot_below_the_epoch_floor_is_rejected() {
    let source = memory("epoch-snapshot-source");
    source.put(b"k", b"v").unwrap();
    source.commit().unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();
    let snapshot = source.export_snapshot().unwrap();

    let target = memory("epoch-snapshot-target");
    let newer = LeaseRecord::grant(
        "node-b",
        lease.epoch + 1,
        Duration::from_secs(60),
        1_700_000_000_000,
    );
    target.apply_lease_record(&newer).unwrap();

    let error = target.apply_snapshot(&snapshot.bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("epoch"));
    assert_eq!(target.seq(), 0);
    assert_eq!(target.epoch(), lease.epoch + 1);
    assert_eq!(target.get(b"k").unwrap(), None);
}

#[test]
fn an_equal_snapshot_reapplies_idempotently() {
    let source = memory("idempotent-snapshot-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();
    let snapshot = source.export_snapshot().unwrap();

    let target = memory("idempotent-snapshot-target");
    target.apply_snapshot(&snapshot.bytes).unwrap();
    let second = target.apply_snapshot(&snapshot.bytes).unwrap();

    assert_eq!(
        (second.seq, second.cv, second.applied),
        (snapshot.seq, snapshot.cv, 0)
    );
    assert_eq!((target.epoch(), second.epoch), (lease.epoch, lease.epoch));
    assert_eq!(target.owner().unwrap().unwrap().owner, "node-a");
}

#[test]
fn segments_continue_on_top_of_a_snapshot_after_rotation() {
    let id = unique("rotated-source");
    let root = root("rotated-source");
    let options = OpenOptions {
        rotate_after_records: 1,
        rotate_after_bytes: 0,
        ..OpenOptions::at(&root)
    };
    let source = open(id, options).unwrap();
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();

    assert!(source.export(0).unwrap().snapshot_required());
    assert!(!source.export(source.seq()).unwrap().snapshot_required());

    let snapshot = source.export_snapshot().unwrap();
    let target = memory("rotated-target");
    target.apply_snapshot(&snapshot.bytes).unwrap();

    source.put(b"c", b"3").unwrap();
    source.commit().unwrap();
    let tail = source.export(target.seq()).unwrap();
    assert!(!tail.snapshot_required());
    assert_eq!(tail.len(), 1);
    target.apply_segment(&tail.encode().unwrap()).unwrap();

    assert_eq!((target.seq(), target.cv()), (source.seq(), source.cv()));
    assert_eq!(target.scan(b"").unwrap(), source.scan(b"").unwrap());
}

#[test]
fn an_applied_snapshot_survives_reopen() {
    let source = memory("snapshot-reopen-source");
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    let lease = source.lease("node-a", Duration::from_secs(60)).unwrap();
    let snapshot = source.export_snapshot().unwrap();

    let id = unique("snapshot-reopen-target");
    let root = root("snapshot-reopen-target");
    let target = open(id.clone(), OpenOptions::at(&root)).unwrap();
    target.apply_snapshot(&snapshot.bytes).unwrap();
    target.evict().unwrap();

    let reopened = open(id, OpenOptions::at(&root)).unwrap();
    assert_eq!(reopened.get(b"a").unwrap(), Some(b"1".to_vec()));
    assert_eq!((reopened.seq(), reopened.cv()), (snapshot.seq, snapshot.cv));
    assert_eq!(reopened.epoch(), lease.epoch);
}

fn unique(name: &str) -> CellId {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    CellId::new("test", format!("{name}-{}-{n}", std::process::id()))
}

fn root(name: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("jsrex-cells-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn memory(name: &str) -> Cell {
    open(unique(name), OpenOptions::memory()).unwrap()
}
