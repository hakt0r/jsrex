//! `jsrex add rt:...`, `jsrex modules` and `jsrex upgrade`; sources are local
//! directories or HTTP(S) base URLs downloaded through the runtime's `fetch`.

use std::path::{Path, PathBuf};
use std::{env, fs};

use rt_plugin::loader::sha256_file;
use rt_plugin::manifest::{file_name, manifest_path, Entry, Manifest};

use crate::registry::{parse::Parsed, types::Handler};

mod download;
mod install;
pub use download::{
    download_module, download_upgrade, installed_specs, is_url, remote_list, wants_download,
    wants_upgrade_download,
};
use install::run_add_in;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    List,
    Upgrade,
}

pub struct Args {
    pub action: Action,
    pub from: Option<String>,
    pub json: bool,
    pub remote: bool,
    pub tui: bool,
}
struct Row {
    specifier: String,
    file: String,
    status: &'static str,
    sha256: String,
}

pub fn from_parsed(parsed: Parsed) -> Result<Args, String> {
    let action = match parsed.command.handler {
        Handler::ModuleUpgrade => Action::Upgrade,
        _ => Action::List,
    };
    Ok(Args {
        action,
        from: parsed.value("from").map(str::to_string),
        json: parsed.boolean("json"),
        remote: parsed.boolean("remote"),
        tui: parsed.boolean("tui"),
    })
}

pub fn run(args: &Args) -> Result<(), String> {
    let dir = modules_dir()?;
    match args.action {
        Action::List => list(&dir, args.json),
        Action::Upgrade => upgrade(&dir, args.from.as_deref(), args.json),
    }
}

pub fn run_add(parsed: Parsed) -> Result<(), String> {
    let dir = modules_dir()?;
    run_add_in(&parsed, &dir)
}

fn upgrade(dir: &Path, from: Option<&str>, json: bool) -> Result<(), String> {
    let existing = load_manifest(dir)?;
    if existing.is_none() && from.is_none() {
        return list(dir, json);
    }
    let mut manifest = existing.unwrap_or_else(|| Manifest::new(rt_core::BUILD_ID));
    if let Some(from) = from {
        if !is_url(Some(from)) {
            reinstall(dir, Path::new(from), &mut manifest)?;
        }
    }
    manifest.build_id = rt_core::BUILD_ID.to_string();
    let removed = rehash(&mut manifest, dir);
    save(dir, &manifest)?;
    report(dir, &manifest, json, &removed);
    Ok(())
}

fn reinstall(dir: &Path, source: &Path, manifest: &mut Manifest) -> Result<(), String> {
    let source_manifest = load_manifest(source)?
        .ok_or_else(|| format!("no module manifest in {}", source.display()))?;
    install::same_build(source, Some(&source_manifest))?;
    let wanted = if manifest.entries.is_empty() {
        source_manifest.specifiers()
    } else {
        manifest.specifiers()
    };
    for spec in wanted {
        if source_manifest.get(&spec).is_some() {
            install::install(&spec, source, Some(&source_manifest), dir, manifest)?;
        }
    }
    install::merge_packages(manifest, Some(&source_manifest));
    Ok(())
}

fn rehash(manifest: &mut Manifest, dir: &Path) -> Vec<String> {
    let mut kept = Vec::new();
    let mut removed = Vec::new();
    for entry in std::mem::take(&mut manifest.entries) {
        let file = file_name(&entry.path).to_string();
        match sha256_file(&dir.join(&file)) {
            Ok(actual) => kept.push(Entry::new(entry.specifier, file, actual)),
            Err(_) => removed.push(entry.specifier),
        }
    }
    manifest.entries = kept;
    removed
}

fn list(dir: &Path, json: bool) -> Result<(), String> {
    match load_manifest(dir)? {
        Some(manifest) => report(dir, &manifest, json, &[]),
        None if json => print_json(dir, None, &[], &[]),
        None => println!("no modules installed in {}", dir.display()),
    }
    Ok(())
}

fn report(dir: &Path, manifest: &Manifest, json: bool, removed: &[String]) {
    let rows = rows(manifest, dir);
    if json {
        print_json(dir, Some(&manifest.build_id), &rows, removed);
    } else {
        print_human(dir, manifest, &rows);
    }
}

fn rows(manifest: &Manifest, dir: &Path) -> Vec<Row> {
    manifest
        .entries
        .iter()
        .map(|entry| row_for(entry, dir))
        .collect()
}

fn row_for(entry: &Entry, dir: &Path) -> Row {
    let file = file_name(&entry.path).to_string();
    let path = dir.join(&file);
    let status = match sha256_file(&path) {
        Ok(actual) if actual.eq_ignore_ascii_case(&entry.sha256) => "ok",
        Ok(_) => "mismatch",
        Err(_) => "missing",
    };
    Row {
        specifier: entry.specifier.clone(),
        file,
        status,
        sha256: entry.sha256.clone(),
    }
}

fn print_human(dir: &Path, manifest: &Manifest, rows: &[Row]) {
    println!("modules in {}", dir.display());
    println!("build {}", manifest.build_id);
    if rows.is_empty() {
        println!("no modules installed");
        return;
    }
    for row in rows {
        let exists = if row.status != "missing" { "yes" } else { "no" };
        println!(
            "{:<16} {:<28} {:<6} {}",
            row.specifier, row.file, exists, row.status
        );
    }
}

fn print_json(dir: &Path, build: Option<&str>, rows: &[Row], removed: &[String]) {
    let modules: Vec<String> = rows.iter().map(row_json).collect();
    let removed: Vec<String> = removed
        .iter()
        .map(|spec| crate::json::string(spec))
        .collect();
    let dir = crate::json::string(&dir.display().to_string());
    let build = build
        .map(crate::json::string)
        .unwrap_or_else(|| "null".to_string());
    println!(
        "{{\"dir\": {dir}, \"buildId\": {build}, \"modules\": [{}], \"removed\": [{}]}}",
        modules.join(", "),
        removed.join(", ")
    );
}

fn row_json(row: &Row) -> String {
    let exists = if row.status != "missing" {
        "true"
    } else {
        "false"
    };
    format!(
        "{{\"specifier\": {}, \"file\": {}, \"exists\": {exists}, \"hash\": {}, \"sha256\": {}}}",
        crate::json::string(&row.specifier),
        crate::json::string(&row.file),
        crate::json::string(row.status),
        crate::json::string(&row.sha256)
    )
}

pub(super) fn modules_dir() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("JSREX_MODULES") {
        return Ok(PathBuf::from(dir));
    }
    let exe = env::current_exe().map_err(|error| format!("cannot locate jsrex: {error}"))?;
    let parent = exe
        .parent()
        .ok_or_else(|| "cannot locate the jsrex directory".to_string())?;
    Ok(parent.join("modules"))
}

fn load_manifest(dir: &Path) -> Result<Option<Manifest>, String> {
    let path = manifest_path(dir);
    if !path.exists() {
        return Ok(None);
    }
    Manifest::read(&path)
        .map(Some)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
}

fn save(dir: &Path, manifest: &Manifest) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    manifest
        .write(&manifest_path(dir))
        .map_err(|error| format!("cannot write the module manifest: {error}"))
}

#[cfg(test)]
mod tests {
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
}
