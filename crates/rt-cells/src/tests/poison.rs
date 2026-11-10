use std::io;

use super::{root, unique};
use crate::open;
use crate::options::OpenOptions;

#[test]
fn a_poisoned_cell_refuses_writes_but_keeps_serving_reads() {
    let id = unique("poison");
    let state = root("poison");
    let cell = open(id, OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();

    cell.poison_for_test("disk gave up");

    assert_eq!(cell.poisoned().as_deref(), Some("disk gave up"));
    let error = cell.commit().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert!(error.to_string().contains("disk gave up"));
    assert_eq!(cell.get(b"k").unwrap(), Some(b"v".to_vec()));
}
