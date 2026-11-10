//! `jsrex add rt:...` — resolving a specifier to modules and copying them in.

use std::fs;
use std::path::{Path, PathBuf};

use rt_plugin::loader::{sha256_bytes, sha256_file};
use rt_plugin::manifest::{file_name, Entry, Manifest, ALL_SPECIFIER};

use crate::registry::parse::Parsed;

use super::{list, load_manifest, save};

pub(super) fn run_add_in(parsed: &Parsed, dir: &Path) -> Result<(), String> {
    let specs = add_specs(&parsed.positionals)?;
    if specs.is_empty() {
        return list(dir, false);
    }
    reject_package_flags(parsed)?;
    let from = parsed.value("from").map(PathBuf::from);
    let source = from.as_deref().unwrap_or(dir);
    let source_manifest = load_manifest(source)?;
    if from.is_some() {
        same_build(source, source_manifest.as_ref())?;
    }
    let mut manifest = load_manifest(dir)?.unwrap_or_else(|| Manifest::new(rt_core::BUILD_ID));
    let mut changed = false;
    for spec in expand(&specs, source_manifest.as_ref())? {
        if from.is_none() && manifest.get(&spec).is_some() {
            println!("{spec} is already installed");
            continue;
        }
        install(&spec, source, source_manifest.as_ref(), dir, &mut manifest)?;
        changed = true;
    }
    if changed {
        merge_packages(&mut manifest, source_manifest.as_ref());
        save(dir, &manifest)?;
    }
    Ok(())
}

pub(super) fn merge_packages(manifest: &mut Manifest, source: Option<&Manifest>) {
    let Some(source) = source else {
        return;
    };
    let present = |spec: &str| manifest.entries.iter().any(|entry| entry.specifier == spec);
    let mut packages = manifest.packages.clone();
    for package in &source.packages {
        let known = packages.iter().any(|item| item.name == package.name);
        if !known && package.members.iter().all(|member| present(member)) {
            packages.push(package.clone());
        }
    }
    manifest.packages = packages;
}

fn expand(specs: &[String], source: Option<&Manifest>) -> Result<Vec<String>, String> {
    let mut expanded = Vec::new();
    for spec in specs {
        for member in expand_one(spec, source)? {
            if !expanded.contains(&member) {
                expanded.push(member);
            }
        }
    }
    Ok(expanded)
}

fn expand_one(spec: &str, source: Option<&Manifest>) -> Result<Vec<String>, String> {
    match source {
        Some(manifest) => manifest
            .expand(spec)
            .map_err(|error| format!("{error}; install it with `jsrex add {spec} --from DIR|URL`")),
        None if spec == ALL_SPECIFIER => Err(format!(
            "{spec} needs a module source with a modules.manifest (use --from)"
        )),
        None => Ok(vec![spec.to_string()]),
    }
}

pub(super) fn same_build(source: &Path, manifest: Option<&Manifest>) -> Result<(), String> {
    let Some(manifest) = manifest else {
        return Ok(());
    };
    if manifest.build_id == rt_core::BUILD_ID {
        return Ok(());
    }
    Err(format!(
        "modules in {} were built for {}, this runtime is {}",
        source.display(),
        manifest.build_id,
        rt_core::BUILD_ID
    ))
}

pub(super) fn add_specs(positionals: &[String]) -> Result<Vec<String>, String> {
    let module = positionals.iter().any(|spec| spec.starts_with("rt:"));
    let package = positionals.iter().any(|spec| !spec.starts_with("rt:"));
    if module && package {
        return Err("cannot mix `rt:` modules with package specs".to_string());
    }
    Ok(positionals.to_vec())
}

pub(super) fn reject_package_flags(parsed: &Parsed) -> Result<(), String> {
    for flag in ["dir", "as", "registry"] {
        if parsed.present(flag) {
            return Err(format!(
                "`--{flag}` applies to vendored packages, not `rt:` modules"
            ));
        }
    }
    Ok(())
}

pub(super) fn install(
    spec: &str,
    source: &Path,
    source_manifest: Option<&Manifest>,
    dir: &Path,
    manifest: &mut Manifest,
) -> Result<(), String> {
    let (name, expected) = source_file(spec, source, source_manifest)?;
    let from = source.join(&name);
    if expected.is_none() && !from.exists() {
        return Err(format!(
            "{spec} is not installed and {} does not carry it; install it with `jsrex add {spec} --from DIR|URL`",
            source.display()
        ));
    }
    if let Some(expected) = expected {
        verify(&from, &expected)?;
    }
    let bytes =
        fs::read(&from).map_err(|error| format!("cannot read {}: {error}", from.display()))?;
    fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let to = dir.join(&name);
    write_atomic(&to, &bytes)?;
    manifest.upsert(Entry::new(spec, name, sha256_bytes(&bytes)));
    println!("installed {spec} -> {}", to.display());
    Ok(())
}

fn write_atomic(to: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = temporary_path(to);
    fs::write(&temporary, bytes)
        .map_err(|error| format!("cannot write {}: {error}", temporary.display()))?;
    fs::rename(&temporary, to).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("cannot write {}: {error}", to.display())
    })
}

fn temporary_path(path: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(".new");
    path.with_file_name(name)
}

fn source_file(
    spec: &str,
    dir: &Path,
    manifest: Option<&Manifest>,
) -> Result<(String, Option<String>), String> {
    match manifest {
        Some(manifest) => {
            let entry = manifest
                .get(spec)
                .ok_or_else(|| format!("{spec} is not provided by {}", dir.display()))?;
            Ok((
                file_name(&entry.path).to_string(),
                Some(entry.sha256.clone()),
            ))
        }
        None => Ok((rt_plugin::loader::default_file_name(spec), None)),
    }
}

fn verify(path: &Path, expected: &str) -> Result<(), String> {
    let actual = sha256_file(path).map_err(|error| error.to_string())?;
    if actual.eq_ignore_ascii_case(expected) {
        return Ok(());
    }
    Err(format!(
        "{} failed its hash check (expected {expected}, got {actual})",
        path.display()
    ))
}
