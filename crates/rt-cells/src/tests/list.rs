use super::{root, unique};
use crate::options::OpenOptions;
use crate::{list, open, EngineKind};

#[test]
fn list_reports_every_directory_sorted() {
    let state = root("list");
    let closed = unique("list-closed");
    let cell = open(closed.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.evict().unwrap();

    let live = unique("list-live");
    let open_cell = open(live.clone(), OpenOptions::at(&state)).unwrap();
    open_cell.put(b"a", b"1").unwrap();
    open_cell.commit().unwrap();

    let rows = list(&OpenOptions::at(&state)).unwrap();
    assert_eq!(rows.len(), 2, "both cells are listed");
    let mut ids = rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
    ids.sort();
    assert_eq!(
        rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>(),
        ids,
        "sorted by class/id"
    );
    let live_row = rows.iter().find(|row| row.id == live.id).unwrap();
    assert_eq!(live_row.engine, EngineKind::Kv);
    assert_eq!(live_row.seq, Some(1));
    assert_eq!(live_row.cv, Some(1));
    assert_eq!(live_row.open_handles, 1);
    assert!(live_row.size > 0);
    assert!(!live_row.legacy);
    let closed_row = rows.iter().find(|row| row.id == closed.id).unwrap();
    assert_eq!(closed_row.open_handles, 0);
    assert_eq!(
        closed_row.seq, None,
        "a closed cell is not opened to list it"
    );
    assert!(closed_row.modified > 0);
    open_cell.evict().unwrap();
}

#[test]
fn list_skips_trash_and_round_trips_encoded_names() {
    let state = root("list-encoded");
    let id = unique("list-encoded");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.evict().unwrap();

    let trashed = crate::destroy(&id, &OpenOptions::at(&state)).unwrap();
    let rows = list(&OpenOptions::at(&state)).unwrap();
    assert!(rows.is_empty(), "trash is not inventory");
    assert!(trashed.token.len() > 1);

    let odd = crate::CellId::new("od d", "a/b");
    let odd_cell = open(odd.clone(), OpenOptions::at(&state)).unwrap();
    odd_cell.evict().unwrap();
    let rows = list(&OpenOptions::at(&state)).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].class, "od d");
    assert_eq!(rows[0].id, "a/b");
    assert_eq!(rows[0].class_dir, "od_20d");
    assert_eq!(rows[0].id_dir, "a_2fb");
}

#[test]
fn list_of_a_missing_root_is_empty() {
    let state = root("list-missing");
    assert!(list(&OpenOptions::at(&state)).unwrap().is_empty());
}
