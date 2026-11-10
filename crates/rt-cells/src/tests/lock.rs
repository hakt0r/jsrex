use std::io;

use super::{root, unique};
use crate::dirlock::DirLock;
use crate::open;
use crate::options::OpenOptions;

#[test]
fn a_second_lock_on_the_same_directory_is_refused() {
    let dir = root("dirlock-twice");
    let _held = DirLock::acquire(&dir).unwrap();
    let error = DirLock::acquire(&dir).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert!(error.to_string().contains("locked by pid"));
}

#[test]
fn open_reports_a_directory_held_by_another_owner() {
    let id = unique("dirlock-open");
    let state = root("dirlock-open");
    let _held = DirLock::acquire(&id.dir(&state)).unwrap();
    let error = match open(id, OpenOptions::at(&state)) {
        Ok(_) => panic!("expected the locked directory to refuse an open"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn evict_releases_the_directory_for_the_next_open() {
    let id = unique("dirlock-evict");
    let state = root("dirlock-evict");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.evict().unwrap();
    let reopened = open(id, OpenOptions::at(&state)).unwrap();
    assert_eq!(reopened.seq(), 0);
}
