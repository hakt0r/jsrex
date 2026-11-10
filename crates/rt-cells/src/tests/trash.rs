use std::fs;
use std::io;
use std::time::Duration;

use super::{root, unique};
use crate::options::OpenOptions;
use crate::{destroy, open, purge, restore, stat, trash, PurgeScope};

fn committed(name: &str, state: &std::path::Path) -> super::CellId {
    let id = unique(name);
    let cell = open(id.clone(), OpenOptions::at(state)).unwrap();
    cell.put(b"k", b"v").unwrap();
    cell.commit().unwrap();
    cell.evict().unwrap();
    id
}

#[test]
fn destroy_refuses_a_cell_with_live_handles() {
    let id = unique("destroy-live");
    let state = root("destroy-live");
    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();

    let error = destroy(&id, &OpenOptions::at(&state)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert!(error.to_string().contains("live handles"));
    cell.evict().unwrap();
}

#[test]
fn destroy_moves_the_cell_and_stat_returns_none() {
    let state = root("destroy-moves");
    let id = committed("destroy-moves", &state);
    let dir = id.dir(&state);
    assert!(dir.is_dir());

    let trashed = destroy(&id, &OpenOptions::at(&state)).unwrap();
    assert_eq!(trashed.class, id.class);
    assert_eq!(trashed.id, id.id);
    assert!(!dir.exists());
    assert!(trashed.dir.is_dir());
    assert!(stat(&id, &OpenOptions::at(&state)).unwrap().is_none());

    let entries = trash(&OpenOptions::at(&state)).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].token, trashed.token);
    assert!(entries[0].size > 0);
}

#[test]
fn restore_returns_the_cell_and_its_values() {
    let state = root("restore");
    let id = committed("restore", &state);
    let trashed = destroy(&id, &OpenOptions::at(&state)).unwrap();

    let restored = restore(&trashed.token, &OpenOptions::at(&state)).unwrap();
    assert_eq!(
        (restored.class.as_str(), restored.id.as_str()),
        (id.class.as_str(), id.id.as_str())
    );
    assert!(restored.dir.is_dir());
    assert!(trash(&OpenOptions::at(&state)).unwrap().is_empty());

    let cell = open(id.clone(), OpenOptions::at(&state)).unwrap();
    assert_eq!(cell.get(b"k").unwrap(), Some(b"v".to_vec()));
    cell.evict().unwrap();
}

#[test]
fn restore_refuses_an_existing_target() {
    let state = root("restore-exists");
    let id = committed("restore-exists", &state);
    let trashed = destroy(&id, &OpenOptions::at(&state)).unwrap();
    fs::create_dir_all(id.dir(&state)).unwrap();

    let error = restore(&trashed.token, &OpenOptions::at(&state)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
}

#[test]
fn restore_rejects_a_malformed_token() {
    let state = root("restore-token");
    for token in ["", "nope", "1", "a-b", "1-2-3"] {
        let error = restore(token, &OpenOptions::at(&state)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}

#[test]
fn trash_lists_newest_first_and_skips_malformed_entries() {
    let state = root("trash-order");
    let first = committed("trash-first", &state);
    let first_trash = destroy(&first, &OpenOptions::at(&state)).unwrap();
    std::thread::sleep(Duration::from_millis(2));
    let second = committed("trash-second", &state);
    let second_trash = destroy(&second, &OpenOptions::at(&state)).unwrap();
    fs::create_dir_all(state.join("cells/.trash/not-a-token")).unwrap();

    let entries = trash(&OpenOptions::at(&state)).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.token.as_str())
            .collect::<Vec<_>>(),
        [second_trash.token.as_str(), first_trash.token.as_str()]
    );
}

#[test]
fn purge_removes_one_token_and_keeps_the_rest() {
    let state = root("purge-token");
    let options = OpenOptions::at(&state);
    let first = destroy(&committed("purge-one", &state), &options).unwrap();
    let second = destroy(&committed("purge-two", &state), &options).unwrap();

    let purged = purge(&options, PurgeScope::Token(first.token.clone())).unwrap();
    assert_eq!(purged.entries.len(), 1);
    assert_eq!(purged.entries[0].token, first.token);
    assert!(purged.bytes > 0);
    assert_eq!(purged.kept, 1);
    assert_eq!(trash(&options).unwrap()[0].token, second.token);
}

#[test]
fn purge_before_respects_the_cutoff() {
    let state = root("purge-before");
    let options = OpenOptions::at(&state);
    let entry = destroy(&committed("purge-before", &state), &options).unwrap();

    let none = purge(&options, PurgeScope::Before(entry.at)).unwrap();
    assert!(none.entries.is_empty());
    assert_eq!(none.kept, 1);

    let all = purge(&options, PurgeScope::Before(entry.at + 1)).unwrap();
    assert_eq!(all.entries.len(), 1);
    assert_eq!(all.kept, 0);
}

#[test]
fn purge_all_clears_valid_entries_and_reports_unknown_tokens() {
    let state = root("purge-all");
    let options = OpenOptions::at(&state);
    destroy(&committed("purge-a", &state), &options).unwrap();
    destroy(&committed("purge-b", &state), &options).unwrap();

    let purged = purge(&options, PurgeScope::All).unwrap();
    assert_eq!(purged.entries.len(), 2);
    assert_eq!(purged.kept, 0);
    assert!(trash(&options).unwrap().is_empty());

    for token in ["", "nope", "1-2-3", "1-1"] {
        let error = purge(&options, PurgeScope::Token(token.to_string())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
