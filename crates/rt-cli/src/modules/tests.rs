use super::*;
use rt_plugin::loader::sha256_bytes;

fn parsed(list: &[&str]) -> Parsed {
    let argv: Vec<String> = list.iter().map(|value| (*value).to_string()).collect();
    crate::registry::parse::parse(&argv).expect("parse")
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("jsrex-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create");
    dir
}

#[test]
fn parses_add_specs_and_source() {
    let first = parsed(&["add", "rt:gpu", "rt:audio", "--from", "/tmp/x"]);
    assert_eq!(first.positionals, ["rt:gpu", "rt:audio"]);
    assert_eq!(first.value("from"), Some("/tmp/x"));
    assert!(parsed(&["add"]).positionals.is_empty());
}

#[test]
fn rejects_mixing_modules_and_packages() {
    let dir = temp_dir("mix");
    let parsed = parsed(&["add", "rt:gpu", "npm:preact"]);
    let error = run_add_in(&parsed, &dir).expect_err("mix");
    assert!(error.contains("cannot mix"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn installs_from_a_source_manifest() {
    let dir = temp_dir("install");
    let source = temp_dir("source");
    let bytes = b"module-bytes";
    let hash = sha256_bytes(bytes);
    fs::write(source.join("librt_demo.so"), bytes).expect("write");
    let mut manifest = Manifest::new(rt_core::BUILD_ID);
    manifest.upsert(Entry::new("rt:demo", "librt_demo.so", &hash));
    manifest.write(&manifest_path(&source)).expect("manifest");
    let source = source.to_str().expect("utf8");
    run_add_in(&parsed(&["add", "rt:demo", "--from", source]), &dir).expect("install");
    let installed = Manifest::read(&manifest_path(&dir)).expect("read");
    assert_eq!(
        installed.get("rt:demo").map(|entry| entry.sha256.as_str()),
        Some(hash.as_str())
    );
    assert!(dir.join("librt_demo.so").exists());
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(source);
}

#[test]
fn rt_all_installs_every_module_in_the_source() {
    let dir = temp_dir("all");
    let source = temp_dir("all-source");
    fs::write(source.join("librt_a.so"), b"a").expect("write");
    fs::write(source.join("librt_b.so"), b"b").expect("write");
    let manifest =
        source_manifest(&[("rt:a", "librt_a.so", b"a"), ("rt:b", "librt_b.so", b"b")]);
    manifest.write(&manifest_path(&source)).expect("manifest");
    let from = source.to_str().expect("utf8");
    run_add_in(&parsed(&["add", "rt:all", "--from", from]), &dir).expect("install all");
    let installed = Manifest::read(&manifest_path(&dir)).expect("read");
    assert_eq!(installed.specifiers(), ["rt:a", "rt:b"]);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&source);
}

#[test]
fn a_virtual_package_installs_its_members() {
    let dir = temp_dir("package");
    let source = temp_dir("package-source");
    fs::write(source.join("librt_client.so"), b"client").expect("write");
    fs::write(source.join("librt_server.so"), b"server").expect("write");
    let mut manifest = source_manifest(&[
        ("rt:http/client", "librt_client.so", b"client"),
        ("rt:http/server", "librt_server.so", b"server"),
    ]);
    manifest.packages.push(rt_plugin::manifest::Package::new(
        "rt:http",
        vec!["rt:http/client".to_string(), "rt:http/server".to_string()],
    ));
    manifest.write(&manifest_path(&source)).expect("manifest");
    let from = source.to_str().expect("utf8");
    run_add_in(&parsed(&["add", "rt:http", "--from", from]), &dir).expect("install package");
    let installed = Manifest::read(&manifest_path(&dir)).expect("read");
    assert_eq!(installed.specifiers(), ["rt:http/client", "rt:http/server"]);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&source);
}

#[test]
fn rt_all_without_a_manifest_is_an_error() {
    let dir = temp_dir("all-empty");
    let source = temp_dir("all-empty-source");
    let from = source.to_str().expect("utf8");
    let error =
        run_add_in(&parsed(&["add", "rt:all", "--from", from]), &dir).expect_err("no manifest");
    assert!(error.contains("modules.manifest"));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&source);
}

fn source_manifest(entries: &[(&str, &str, &[u8])]) -> Manifest {
    let mut manifest = Manifest::new(rt_core::BUILD_ID);
    for (specifier, file, bytes) in entries {
        manifest.upsert(Entry::new(*specifier, *file, sha256_bytes(bytes)));
    }
    manifest
}

#[test]
fn upgrade_drops_missing_files() {
    let dir = temp_dir("upgrade");
    let bytes = b"keep";
    let hash = sha256_bytes(bytes);
    fs::write(dir.join("librt_keep.so"), bytes).expect("write");
    let mut manifest = Manifest::new(rt_core::BUILD_ID);
    manifest.upsert(Entry::new("rt:keep", "librt_keep.so", &hash));
    manifest.upsert(Entry::new("rt:gone", "librt_gone.so", "00"));
    manifest.write(&manifest_path(&dir)).expect("manifest");
    upgrade(&dir, None, false).expect("upgrade");
    let upgraded = Manifest::read(&manifest_path(&dir)).expect("read");
    assert!(upgraded.get("rt:keep").is_some());
    assert!(upgraded.get("rt:gone").is_none());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn upgrade_rewrites_a_stale_build_id() {
    let dir = temp_dir("upgrade-build");
    let bytes = b"keep";
    fs::write(dir.join("librt_keep.so"), bytes).expect("write");
    let mut manifest = Manifest::new("stale-build");
    manifest.upsert(Entry::new("rt:keep", "librt_keep.so", sha256_bytes(bytes)));
    manifest.write(&manifest_path(&dir)).expect("manifest");
    upgrade(&dir, None, false).expect("upgrade");
    let upgraded = Manifest::read(&manifest_path(&dir)).expect("read");
    assert_eq!(upgraded.build_id, rt_core::BUILD_ID);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn upgrade_from_a_source_keeps_the_installed_selection() {
    let dir = temp_dir("upgrade-selection");
    let source = temp_dir("upgrade-selection-source");
    fs::write(source.join("librt_a.so"), b"a2").expect("write");
    fs::write(source.join("librt_b.so"), b"b2").expect("write");
    source_manifest(&[("rt:a", "librt_a.so", b"a2"), ("rt:b", "librt_b.so", b"b2")])
        .write(&manifest_path(&source))
        .expect("manifest");
    fs::write(dir.join("librt_a.so"), b"a1").expect("write");
    let mut installed = Manifest::new(rt_core::BUILD_ID);
    installed.upsert(Entry::new("rt:a", "librt_a.so", sha256_bytes(b"a1")));
    installed.write(&manifest_path(&dir)).expect("manifest");
    let from = source.to_str().expect("utf8");
    upgrade(&dir, Some(from), false).expect("upgrade");
    let upgraded = Manifest::read(&manifest_path(&dir)).expect("read");
    assert_eq!(upgraded.specifiers(), ["rt:a"]);
    assert!(upgraded.get("rt:b").is_none());
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&source);
}

#[test]
fn upgrade_rejects_a_source_for_another_build() {
    let dir = temp_dir("upgrade-mismatch");
    let source = temp_dir("upgrade-mismatch-source");
    let mut foreign = Manifest::new("other-build");
    foreign.upsert(Entry::new("rt:a", "librt_a.so", sha256_bytes(b"a")));
    foreign.write(&manifest_path(&source)).expect("manifest");
    let mut installed = Manifest::new(rt_core::BUILD_ID);
    installed.upsert(Entry::new("rt:a", "librt_a.so", sha256_bytes(b"a")));
    installed.write(&manifest_path(&dir)).expect("manifest");
    let from = source.to_str().expect("utf8");
    let error = upgrade(&dir, Some(from), false).expect_err("mismatch");
    assert!(error.contains("were built for"));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&source);
}
