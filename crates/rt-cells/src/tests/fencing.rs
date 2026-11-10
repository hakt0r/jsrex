use std::io;
use std::time::Duration;

use super::{root, unique};
use crate::open;
use crate::options::OpenOptions;

#[test]
fn a_fenced_cell_refuses_a_commit_without_a_lease() {
    let id = unique("fenceless");
    let state = root("fenceless");
    let cell = open(id, fenced(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    let error = cell.commit().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn a_fenced_cell_accepts_the_live_owner_epoch() {
    let id = unique("fenced");
    let state = root("fenced");
    let cell = open(id, fenced(&state)).unwrap();
    let lease = cell.lease("owner", Duration::from_secs(60)).unwrap();
    cell.put(b"k", b"v").unwrap();

    cell.commit_with("owner", lease.epoch).unwrap();
    let error = cell.commit_with("owner", lease.epoch + 1).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn an_unfenced_cell_needs_no_lease() {
    let id = unique("unfenced");
    let state = root("unfenced");
    let cell = open(id, OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
}

fn fenced(state: &std::path::Path) -> OpenOptions {
    OpenOptions {
        fenced: true,
        ..OpenOptions::at(state)
    }
}
