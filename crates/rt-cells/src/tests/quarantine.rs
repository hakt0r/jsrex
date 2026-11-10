use std::io;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::unique;
use crate::options::OpenOptions;
use crate::{open, LeaseRecord};

const QUARANTINE: &str = "rt-cells: cell is quarantined; resync required";

#[test]
fn quarantine_refuses_writes_but_serves_reads() {
    let cell = open(unique("quarantine"), OpenOptions::memory()).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();

    cell.quarantine(7).unwrap();
    assert_eq!(cell.quarantined(), Some(7));

    for error in [
        cell.put(b"k", b"x").unwrap_err(),
        cell.delete(b"k").unwrap_err(),
        cell.commit().unwrap_err(),
    ] {
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(error.to_string(), QUARANTINE);
    }

    assert_eq!(cell.get(b"k").unwrap(), Some(b"v".to_vec()));
    assert_eq!(
        cell.scan(b"").unwrap(),
        vec![(b"k".to_vec(), b"v".to_vec())]
    );
}

#[test]
fn quarantine_accepts_an_older_snapshot() {
    let source = open(unique("quarantine-source"), OpenOptions::memory()).unwrap();
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();
    let snapshot = source.export_snapshot().unwrap();
    let expected = source.scan(b"").unwrap();

    let target = open(unique("quarantine-target"), OpenOptions::memory()).unwrap();
    for value in [b"x", b"y", b"z"] {
        target.put(b"diverge", value).unwrap();
        target.commit().unwrap();
    }
    assert!(target.seq() > snapshot.seq);

    target.quarantine(snapshot.seq).unwrap();
    target.apply_snapshot(&snapshot.bytes).unwrap();

    assert_eq!(target.seq(), snapshot.seq);
    assert_eq!(target.cv(), snapshot.cv);
    assert_eq!(target.scan(b"").unwrap(), expected);
    assert_eq!(target.quarantined(), None);
}

#[test]
fn rejoining_stale_segment_says_resync() {
    let source = open(unique("resync-source"), OpenOptions::memory()).unwrap();
    let lease = source.lease("owner-a", Duration::from_secs(60)).unwrap();
    source.put_if("owner-a", lease.epoch, b"k", b"v").unwrap();
    source.commit().unwrap();
    let segment = source.export(0).unwrap();

    let target = open(unique("resync-target"), OpenOptions::memory()).unwrap();
    let ttl = Duration::from_secs(60);
    let record = LeaseRecord::grant("owner-b", lease.epoch + 1, ttl, expires_at(ttl));
    target.apply_lease_record(&record).unwrap();
    assert!(target.epoch() > lease.epoch);

    let error = target.apply(&segment).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error
        .to_string()
        .starts_with("rt-cells: resync required (local seq"));
}

#[test]
fn unquarantined_stale_snapshot_still_rejected() {
    let source = open(unique("stale-source"), OpenOptions::memory()).unwrap();
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    let snapshot = source.export_snapshot().unwrap();

    let target = open(unique("stale-target"), OpenOptions::memory()).unwrap();
    target.put(b"a", b"1").unwrap();
    target.commit().unwrap();
    target.put(b"b", b"2").unwrap();
    target.commit().unwrap();

    let error = target.apply_snapshot(&snapshot.bytes).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().starts_with("rt-cells: stale snapshot"));
}

fn expires_at(ttl: Duration) -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + ttl.as_millis() as u64
}
