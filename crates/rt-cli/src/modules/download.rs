//! Downloading `rt:` modules from an HTTP(S) release directory.

use std::env;
use std::path::Path;

use crate::registry::parse::Parsed;

use super::install::{add_specs, reject_package_flags};
use super::{load_manifest, modules_dir, Args};

pub fn is_url(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.starts_with("http://") || value.starts_with("https://"))
}

/// Whether `add` should download rather than copy from a local directory.
pub fn wants_download(parsed: &Parsed) -> bool {
    let has_specs = parsed
        .positionals
        .iter()
        .any(|spec| spec.starts_with("rt:"));
    if !has_specs {
        return false;
    }
    is_url(parsed.value("from"))
        || (parsed.value("from").is_none() && env::var_os("JSREX_MODULES_URL").is_some())
}

pub fn download_module(root: &Path, parsed: &Parsed) -> Result<String, String> {
    reject_package_flags(parsed)?;
    let specs: Vec<String> = add_specs(&parsed.positionals)?
        .into_iter()
        .filter(|spec| spec.starts_with("rt:"))
        .collect();
    let base = base_url(parsed.value("from"))?;
    download(root, &base, &specs, false, false, parsed.boolean("tui"))
}

/// Upgrade only the modules that are already installed at the download source.
pub fn download_upgrade(root: &Path, args: &Args) -> Result<String, String> {
    let base = base_url(args.from.as_deref())?;
    let specs = installed_specs()?;
    download(root, &base, &specs, false, args.json, args.tui)
}

/// Whether `upgrade` should fetch from a release instead of the local manifest.
pub fn wants_upgrade_download(args: &Args) -> bool {
    is_url(args.from.as_deref())
        || (args.from.is_none() && env::var_os("JSREX_MODULES_URL").is_some())
}

pub fn installed_specs() -> Result<Vec<String>, String> {
    let dir = modules_dir()?;
    Ok(load_manifest(&dir)?
        .map(|manifest| manifest.specifiers())
        .unwrap_or_default())
}

pub fn remote_list(root: &Path, args: &Args) -> Result<String, String> {
    let base = base_url(args.from.as_deref())?;
    download(root, &base, &[], true, args.json, false)
}

fn base_url(from: Option<&str>) -> Result<String, String> {
    from.map(str::to_string)
        .or_else(|| env::var("JSREX_MODULES_URL").ok())
        .ok_or_else(|| "module download needs `--from URL` or JSREX_MODULES_URL".to_string())
}

fn download(
    root: &Path,
    base: &str,
    specs: &[String],
    list: bool,
    json: bool,
    tui: bool,
) -> Result<String, String> {
    let dir = modules_dir()?;
    let specs = specs
        .iter()
        .map(|spec| crate::json::string(spec))
        .collect::<Vec<_>>()
        .join(", ");
    let options = crate::json::object(&[
        ("base", Some(crate::json::string(base))),
        ("buildId", Some(crate::json::string(rt_core::BUILD_ID))),
        ("dir", Some(crate::json::string(&dir.display().to_string()))),
        ("specs", Some(format!("[{specs}]"))),
        ("list", Some(list.to_string())),
        ("json", Some(json.to_string())),
        ("tui", Some(tui.to_string())),
    ]);
    crate::client::module(root, &["cli", "modules.js"], "__jsrexModules", &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_http_sources() {
        assert!(is_url(Some("https://host/modules")));
        assert!(is_url(Some("http://host")));
        assert!(!is_url(Some("/tmp/modules")));
        assert!(!is_url(None));
    }

    #[test]
    fn rejects_mixing_modules_and_packages_on_download() {
        let argv: Vec<String> = ["add", "rt:gpu", "npm:preact"]
            .iter()
            .map(|value| (*value).to_string())
            .collect();
        let parsed = crate::registry::parse::parse(&argv).expect("parse");
        let error = download_module(Path::new("."), &parsed).expect_err("mix");
        assert!(error.contains("cannot mix"));
    }

    #[test]
    fn rejects_vendor_flags_on_module_downloads() {
        let argv: Vec<String> = ["add", "rt:gpu", "--from", "https://host", "--dir", "."]
            .iter()
            .map(|value| (*value).to_string())
            .collect();
        let parsed = crate::registry::parse::parse(&argv).expect("parse");
        let error = download_module(Path::new("."), &parsed).expect_err("flag");
        assert!(error.contains("--dir"));
    }
}
