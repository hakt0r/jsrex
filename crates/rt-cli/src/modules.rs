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
mod tests;
