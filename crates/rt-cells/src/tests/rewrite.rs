use std::io;

use super::{root, unique};
use crate::open;
use crate::options::OpenOptions;

#[test]
fn replace_snapshot_is_a_compare_and_swap() {
    let state = root("rewrite");
    let cell = open(unique("rewrite"), OpenOptions::at(&state)).unwrap();
    cell.put(b"a", b"1").unwrap();
    cell.commit().unwrap();
    let base = cell.export_snapshot().unwrap();

    let scratch = open(unique("rewrite-scratch"), OpenOptions::at(&state)).unwrap();
    scratch.apply_snapshot(&base.bytes).unwrap();
    scratch.put(b"b", b"2").unwrap();
    scratch.commit().unwrap();
    let next = scratch.export_snapshot().unwrap();
    scratch.evict().unwrap();

    let applied = cell.replace_snapshot(&next.bytes, base.seq).unwrap();
    assert_eq!(applied.seq, base.seq + 1);
    assert_eq!(cell.get(b"a").unwrap(), Some(b"1".to_vec()));
    assert_eq!(cell.get(b"b").unwrap(), Some(b"2".to_vec()));

    let error = cell.replace_snapshot(&next.bytes, base.seq).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert!(error.to_string().contains("rewrite conflict"));
    cell.evict().unwrap();
}

#[test]
fn replace_refuses_when_the_cell_moved_meanwhile() {
    let state = root("rewrite-race");
    let cell = open(unique("rewrite-race"), OpenOptions::at(&state)).unwrap();
    cell.put(b"a", b"1").unwrap();
    cell.commit().unwrap();
    let base = cell.export_snapshot().unwrap();

    cell.put(b"c", b"3").unwrap();
    cell.commit().unwrap();

    let scratch = open(unique("rewrite-race-scratch"), OpenOptions::at(&state)).unwrap();
    scratch.apply_snapshot(&base.bytes).unwrap();
    scratch.put(b"b", b"2").unwrap();
    scratch.commit().unwrap();
    let next = scratch.export_snapshot().unwrap();
    scratch.evict().unwrap();

    let error = cell.replace_snapshot(&next.bytes, base.seq).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert_eq!(
        cell.get(b"c").unwrap(),
        Some(b"3".to_vec()),
        "the concurrent commit survived"
    );
    cell.evict().unwrap();
}
