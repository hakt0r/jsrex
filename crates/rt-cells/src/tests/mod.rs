use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::id::CellId;
use crate::options::OpenOptions;
use crate::{open, MAX_KEY_LEN, MAX_VALUE_LEN};

mod apply_file;
mod concurrency;
mod durability;
mod fencing;
mod history;
mod lease;
mod list;
mod lock;
mod poison;
mod quarantine;
mod recovery;
mod rewrite;
mod safety;
mod trash;
mod wake;

static NEXT: AtomicU64 = AtomicU64::new(0);

pub(super) fn unique(name: &str) -> CellId {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    CellId::new("test", format!("{name}-{}-{n}", std::process::id()))
}

pub(super) fn root(name: &str) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("jsrex-cells-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn reads_see_uncommitted_writes_and_deletes() {
    let cell = open(unique("read-writes"), OpenOptions::memory()).unwrap();
    assert_eq!(cell.get(b"a").unwrap(), None);
    cell.put(b"a", b"1").unwrap();
    cell.put(b"b", b"2").unwrap();
    assert_eq!(cell.get(b"a").unwrap(), Some(b"1".to_vec()));
    cell.delete(b"a").unwrap();
    assert_eq!(cell.get(b"a").unwrap(), None);
    assert_eq!(
        cell.scan(b"").unwrap(),
        vec![(b"b".to_vec(), b"2".to_vec())]
    );
}

#[test]
fn commit_writes_one_record_and_bumps_cv() {
    let cell = open(unique("commit"), OpenOptions::memory()).unwrap();
    cell.put(b"a", b"1").unwrap();

    let first = cell.commit().unwrap();
    assert_eq!((first.seq, first.cv), (1, 1));
    assert_eq!(first.delta.added, vec![(b"a".to_vec(), b"1".to_vec())]);
    assert_eq!(cell.export(0).unwrap().len(), 1);

    let second = cell.commit().unwrap();
    assert_eq!((second.seq, second.cv), (2, 2));
    assert_eq!(cell.export(0).unwrap().len(), 2);
    assert_eq!(cell.export(1).unwrap().len(), 1);
}

#[test]
fn failed_commit_leaves_state_and_pending_unchanged() {
    let cell = open(unique("failed-commit"), OpenOptions::memory()).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.inner().store().unwrap().fail_next_write();

    let error = cell.commit().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!((cell.seq(), cell.cv()), (0, 0));
    assert_eq!(cell.get(b"k").unwrap(), Some(b"v".to_vec()));
    assert!(cell.export(0).unwrap().is_empty());

    let commit = cell.commit().unwrap();
    assert_eq!((commit.seq, commit.cv), (1, 1));
    assert_eq!(commit.delta.added, vec![(b"k".to_vec(), b"v".to_vec())]);
}

#[test]
fn snapshot_and_reopen_restore_identical_state() {
    let id = unique("snapshot");
    let state = root("snapshot");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"story:a", b"one").unwrap();
    cell.put(b"story:b", b"two").unwrap();
    cell.commit().unwrap();
    cell.snapshot().unwrap();

    cell.put(b"page:1", b"home").unwrap();
    cell.put(b"story:a", b"uno").unwrap();
    cell.delete(b"story:b").unwrap();
    cell.commit().unwrap();

    let expected = cell.scan(b"").unwrap();
    let counters = (cell.seq(), cell.cv());
    cell.evict().unwrap();

    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.scan(b"").unwrap(), expected);
    assert_eq!((reopened.seq(), reopened.cv()), counters);
}

#[test]
fn prefix_scan_is_sorted_and_filtered() {
    let cell = open(unique("prefix"), OpenOptions::memory()).unwrap();
    cell.put(b"story:b", b"2").unwrap();
    cell.put(b"story:a", b"1").unwrap();
    cell.put(b"page:1", b"home").unwrap();
    assert_eq!(
        cell.scan(b"story:").unwrap(),
        vec![
            (b"story:a".to_vec(), b"1".to_vec()),
            (b"story:b".to_vec(), b"2".to_vec()),
        ]
    );
}

#[test]
fn scan_handles_an_all_ff_prefix_and_merges_pending() {
    let cell = open(unique("ff-prefix"), OpenOptions::memory()).unwrap();
    cell.put(&[0xFF], b"a").unwrap();
    cell.put(&[0xFF, 0x00], b"b").unwrap();
    cell.put(&[0xFF, 0xFF], b"c").unwrap();
    cell.put(&[0xFE], b"d").unwrap();
    cell.commit().unwrap();

    cell.put(&[0xFF, 0x01], b"e").unwrap();
    cell.delete(&[0xFF, 0x00]).unwrap();
    assert_eq!(
        cell.scan(&[0xFF]).unwrap(),
        vec![
            (vec![0xFF], b"a".to_vec()),
            (vec![0xFF, 0x01], b"e".to_vec()),
            (vec![0xFF, 0xFF], b"c".to_vec()),
        ]
    );
    assert_eq!(cell.scan(&[0xFF, 0xFF]).unwrap().len(), 1);
    assert_eq!(cell.scan(b"\xFF\xFF\xFF").unwrap(), Vec::new());
}

#[test]
fn lease_records_are_hidden_from_user_reads() {
    let cell = open(unique("reserved"), OpenOptions::memory()).unwrap();
    cell.lease("node-a", Duration::from_secs(60)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();

    assert_eq!(cell.get(b"\x00jsrex/lease").unwrap(), None);
    assert!(cell.scan(b"\x00jsrex/").unwrap().is_empty());
    assert_eq!(
        cell.scan(b"").unwrap(),
        vec![(b"k".to_vec(), b"v".to_vec())]
    );
}

#[test]
fn evict_then_reopen_keeps_committed_values() {
    let id = unique("evict");
    let state = root("evict");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.evict().unwrap();

    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.get(b"k").unwrap(), Some(b"v".to_vec()));
    assert_eq!((reopened.seq(), reopened.cv()), (1, 1));
}

#[test]
fn watch_drains_one_delta_per_matching_commit() {
    let cell = open(unique("watch"), OpenOptions::memory()).unwrap();
    let watch = cell.watch(b"story:").unwrap();

    cell.put(b"story:a", b"1").unwrap();
    let commit = cell.commit().unwrap();
    let deltas = watch.drain().unwrap();
    assert_eq!(deltas.len(), 1);
    assert_eq!((deltas[0].seq, deltas[0].cv), (commit.seq, commit.cv));
    assert_eq!(
        deltas[0].delta.added,
        vec![(b"story:a".to_vec(), b"1".to_vec())]
    );
    assert!(watch.drain().unwrap().is_empty());

    cell.put(b"page:1", b"home").unwrap();
    cell.commit().unwrap();
    assert!(watch.drain().unwrap().is_empty());
}

#[test]
fn two_handles_share_committed_state_and_deltas() {
    let id = unique("shared");
    let first = open(id.clone(), OpenOptions::memory()).unwrap();
    let second = open(id, OpenOptions::memory()).unwrap();
    let watch = second.watch(b"").unwrap();

    first.put(b"k", b"v").unwrap();
    first.commit().unwrap();

    assert_eq!(second.get(b"k").unwrap(), Some(b"v".to_vec()));
    let deltas = watch.drain().unwrap();
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].delta.added, vec![(b"k".to_vec(), b"v".to_vec())]);
}

#[test]
fn bounds_and_evicted_handles_are_errors() {
    let id = unique("bounds");
    let state = root("bounds");
    let cell = open(id, OpenOptions::at(&state)).unwrap();

    let long_key = vec![b'k'; MAX_KEY_LEN + 1];
    assert_eq!(
        cell.put(&long_key, b"v").unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    let long_value = vec![b'v'; MAX_VALUE_LEN + 1];
    assert_eq!(
        cell.put(b"k", &long_value).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );

    let watch = cell.watch(b"").unwrap();
    cell.evict().unwrap();
    assert_eq!(
        cell.get(b"k").unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(cell.commit().unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(watch.drain().unwrap_err().kind(), io::ErrorKind::BrokenPipe);
}
