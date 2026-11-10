use super::{root, unique};
use crate::open;
use crate::options::OpenOptions;

#[test]
fn apply_file_applies_a_segment() {
    let state = root("apply-file");
    let source = open(unique("apply-source"), OpenOptions::at(&state)).unwrap();
    source.put(b"k", b"v").unwrap();
    source.commit().unwrap();
    let segment = source.export(0).unwrap().encode().unwrap();
    let path = state.join("segment.bin");
    std::fs::write(&path, &segment).unwrap();
    source.evict().unwrap();

    let target = open(unique("apply-target"), OpenOptions::at(&state)).unwrap();
    let applied = target.apply_file(&path).unwrap();
    assert_eq!(applied.applied, 1);
    assert_eq!(target.get(b"k").unwrap(), Some(b"v".to_vec()));
    target.evict().unwrap();
}

#[test]
fn apply_file_applies_a_snapshot() {
    let state = root("apply-file-snapshot");
    let source = open(unique("snap-source"), OpenOptions::at(&state)).unwrap();
    source.put(b"k", b"v").unwrap();
    source.commit().unwrap();
    let snapshot = source.export_snapshot().unwrap();
    let path = state.join("snapshot.bin");
    std::fs::write(&path, &snapshot.bytes).unwrap();
    source.evict().unwrap();

    let target = open(unique("snap-target"), OpenOptions::at(&state)).unwrap();
    target.apply_file(&path).unwrap();
    assert_eq!(target.get(b"k").unwrap(), Some(b"v".to_vec()));
    target.evict().unwrap();
}

#[test]
fn apply_file_reports_a_missing_or_corrupt_file() {
    let state = root("apply-file-bad");
    let target = open(unique("bad-target"), OpenOptions::at(&state)).unwrap();
    let missing = target.apply_file(&state.join("missing.bin")).unwrap_err();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    let corrupt = state.join("corrupt.bin");
    std::fs::write(&corrupt, b"not a segment").unwrap();
    assert!(target.apply_file(&corrupt).is_err());
    target.evict().unwrap();
}
