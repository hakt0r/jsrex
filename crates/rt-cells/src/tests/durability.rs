use super::{root, unique};
use crate::open;
use crate::options::OpenOptions;

#[test]
fn snapshot_prunes_the_replication_log_and_keeps_state() {
    let id = unique("prune");
    let state = root("prune");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"a", b"1").unwrap();
    cell.commit().unwrap();
    cell.put(b"b", b"2").unwrap();
    cell.commit().unwrap();
    assert_eq!(cell.export(0).unwrap().len(), 2);

    cell.snapshot().unwrap();
    let pruned = cell.export(0).unwrap();
    assert!(pruned.is_empty());
    assert!(pruned.snapshot_required());
    assert_eq!(cell.export(cell.seq()).unwrap().len(), 0);
    assert!(!cell.export(cell.seq()).unwrap().snapshot_required());

    let expected = cell.scan(b"").unwrap();
    let counters = (cell.seq(), cell.cv());
    cell.evict().unwrap();
    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.scan(b"").unwrap(), expected);
    assert_eq!((reopened.seq(), reopened.cv()), counters);
}

#[test]
fn an_immediate_commit_survives_drop_and_reopen() {
    let id = unique("drop-reopen");
    let state = root("drop-reopen");
    {
        let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
        cell.put(b"a", b"1").unwrap();
        cell.commit().unwrap();
        cell.put(b"b", b"2").unwrap();
        cell.commit().unwrap();
    }

    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.get(b"a").unwrap(), Some(b"1".to_vec()));
    assert_eq!(reopened.get(b"b").unwrap(), Some(b"2".to_vec()));
    assert_eq!((reopened.seq(), reopened.cv()), (2, 2));
}

#[test]
fn the_rotation_threshold_prunes_the_log_before_a_commit() {
    let id = unique("threshold");
    let state = root("threshold");
    let options = OpenOptions {
        rotate_after_records: 2,
        rotate_after_bytes: 0,
        ..OpenOptions::at(&state)
    };
    let cell = open(id.clone(), options).unwrap();
    for index in 0..3u8 {
        cell.put(&[b'k', index], b"v").unwrap();
        cell.commit().unwrap();
    }

    let pruned = cell.export(0).unwrap();
    assert!(pruned.snapshot_required());
    assert_eq!(pruned.len(), 1);
    assert_eq!(cell.export(2).unwrap().len(), 1);

    let expected = cell.scan(b"").unwrap();
    let counters = (cell.seq(), cell.cv());
    cell.evict().unwrap();
    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.scan(b"").unwrap(), expected);
    assert_eq!((reopened.seq(), reopened.cv()), counters);
}

#[test]
fn a_memory_cell_holds_state_until_evict() {
    let id = unique("memory");
    let cell = open(id.clone(), OpenOptions::memory()).unwrap();
    cell.put(b"a", b"1").unwrap();
    cell.commit().unwrap();
    cell.evict().unwrap();

    let reopened = open(id, OpenOptions::memory()).unwrap();
    assert_eq!(reopened.seq(), 0);
    assert_eq!(reopened.get(b"a").unwrap(), None);
}

#[test]
fn apply_and_export_converge_across_cells() {
    let source = open(unique("converge-source"), OpenOptions::memory()).unwrap();
    let target = open(unique("converge-target"), OpenOptions::memory()).unwrap();
    source.put(b"a", b"1").unwrap();
    source.commit().unwrap();
    source.put(b"b", b"2").unwrap();
    source.commit().unwrap();

    let segment = source.export(0).unwrap();
    let applied = target.apply(&segment).unwrap();
    assert_eq!((applied.seq, applied.applied), (2, 2));
    assert_eq!(target.scan(b"").unwrap(), source.scan(b"").unwrap());
    assert_eq!(source.export(0).unwrap(), segment);
}

#[test]
fn a_reopened_cell_keeps_its_replication_log() {
    let id = unique("log-reopen");
    let state = root("log-reopen");
    {
        let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
        cell.put(b"a", b"1").unwrap();
        cell.commit().unwrap();
        cell.put(b"b", b"2").unwrap();
        cell.commit().unwrap();
    }

    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.export(0).unwrap().len(), 2);
    assert_eq!(reopened.export(0).unwrap().seq(), 2);
    assert!(!reopened.export(0).unwrap().snapshot_required());
}

#[test]
fn a_poisoned_cell_still_evicts_and_reopens() {
    let id = unique("poison-evict");
    let state = root("poison-evict");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.poison_for_test("disk gave up");

    assert!(cell.commit().is_err());
    cell.evict().unwrap();
    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.get(b"k").unwrap(), Some(b"v".to_vec()));
    assert_eq!(reopened.poisoned(), None);
}
