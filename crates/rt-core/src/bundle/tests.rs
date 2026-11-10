use super::*;

#[test]
fn payload_round_trips() {
    let mut bundle = Bundle::new("main.mjs").expect("bundle");
    bundle
        .add_blob("main.mjs", b"console.log(1)".to_vec())
        .expect("blob");
    bundle.add_blob("data/x.bin", vec![0, 1, 2]).expect("blob");
    bundle.add_import_map(r#"{"imports":{}}"#);

    let decoded = Bundle::decode(&bundle.encode()).expect("decode");
    assert_eq!(decoded.entry(), "main.mjs");
    assert_eq!(decoded.import_map(), Some(r#"{"imports":{}}"#));
    assert_eq!(decoded.entries.len(), 2);
    assert_eq!(decoded.entries[1].bytes, vec![0, 1, 2]);
}

#[test]
fn appended_payload_is_found() {
    let dir = std::env::temp_dir().join("jsrex-bundle-append");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("exe");
    fs::write(&exe, b"binary").unwrap();

    let mut bundle = Bundle::new("main.mjs").unwrap();
    bundle.add_blob("main.mjs", b"export {}".to_vec()).unwrap();
    let out = dir.join("app");
    bundle.append_to(&exe, &out).unwrap();

    let found = Bundle::read(&out).unwrap().expect("bundle");
    assert_eq!(found.entry(), "main.mjs");
    assert!(Bundle::read(&exe).unwrap().is_none());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn directories_and_skip_list() {
    let dir = std::env::temp_dir().join("jsrex-bundle-dir");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::create_dir_all(dir.join(".git")).unwrap();
    fs::write(dir.join("main.mjs"), b"main").unwrap();
    fs::write(dir.join("sub/x.txt"), b"x").unwrap();
    fs::write(dir.join(".git/HEAD"), b"no").unwrap();

    let mut bundle = Bundle::new("main.mjs").unwrap();
    bundle.add_dir("", &dir).unwrap();
    let paths: Vec<&str> = bundle
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&"main.mjs"));
    assert!(paths.contains(&"sub/x.txt"));
    fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn linked_directories_are_embedded_and_loops_are_skipped() {
    let dir = std::env::temp_dir().join("jsrex-bundle-link");
    let shared = std::env::temp_dir().join("jsrex-bundle-link-shared");
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&shared);
    fs::create_dir_all(&shared).unwrap();
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("main.mjs"), b"main").unwrap();
    fs::write(shared.join("ui.jsx"), b"ui").unwrap();
    std::os::unix::fs::symlink(&shared, dir.join("shared")).unwrap();
    std::os::unix::fs::symlink(&dir, dir.join("loop")).unwrap();
    std::os::unix::fs::symlink(dir.join("missing"), dir.join("dangling")).unwrap();

    let mut bundle = Bundle::new("main.mjs").unwrap();
    bundle
        .add_dir("", &dir)
        .expect("a linked directory must embed, not fail");
    let paths: Vec<&str> = bundle
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert!(
        paths.contains(&"shared/ui.jsx"),
        "a linked tree is embedded"
    );
    assert!(paths.contains(&"main.mjs"));
    assert_eq!(paths.len(), 2, "the loop and the dangling link are skipped");
    fs::remove_dir_all(&dir).unwrap();
    fs::remove_dir_all(&shared).unwrap();
}

#[test]
fn pruning_drops_unreachable_files_and_keeps_the_entry() {
    let mut bundle = Bundle::new("main.js").expect("bundle");
    bundle
        .add_blob("main.js", "import './util.js'")
        .expect("blob");
    bundle
        .add_blob("util.js", "export const util = 1")
        .expect("blob");
    bundle
        .add_blob("unused.js", "export const unused = 1")
        .expect("blob");
    bundle
        .add_blob("vendor/preact/x.js", "export const x = 1")
        .expect("blob");
    bundle.add_blob("note.txt", "kept").expect("blob");

    bundle.retain_reachable();

    let paths: Vec<&str> = bundle
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(
        paths,
        vec!["main.js", "util.js", "vendor/preact/x.js", "note.txt"]
    );
}

#[test]
fn rejects_paths_that_escape_the_root() {
    let mut bundle = Bundle::new("main.mjs").unwrap();
    assert!(bundle.add_blob("../secret", Vec::new()).is_err());
    assert!(bundle.add_blob("/abs", Vec::new()).is_ok());
    assert!(bundle.add_blob("ok/../no", Vec::new()).is_err());
}
