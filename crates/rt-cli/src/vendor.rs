//! Argument parsing and the JS bootstrap for `jsrex add` and `jsrex rm`.
//!
//! The flags and arity come from the command registry; this module only maps a
//! parsed command into the vendor handler's options.

use std::path::Path;

use crate::registry::parse::Parsed;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Add,
    Remove,
}

pub struct Args {
    pub mode: Mode,
    pub spec: String,
    pub dir: Option<String>,
    pub registries: Vec<String>,
    pub alias: Option<String>,
}

pub fn from_parsed(mode: Mode, parsed: Parsed) -> Result<Args, String> {
    let mut registries = Vec::new();
    for registry in parsed.values("registry") {
        registries.push(parse_registry(registry)?);
    }
    Ok(Args {
        mode,
        spec: parsed
            .require_positional(0)
            .map_err(|error| error.to_string())?
            .to_string(),
        dir: parsed.value("dir").map(str::to_string),
        registries,
        alias: parsed.value("as").map(str::to_string),
    })
}

pub fn module(root: &Path, args: &Args) -> Result<String, String> {
    let registries = args
        .registries
        .iter()
        .map(|entry| crate::json::string(entry));
    let options = crate::json::object(&[
        ("mode", Some(crate::json::string(mode_name(args.mode)))),
        ("spec", Some(crate::json::string(&args.spec))),
        ("dir", args.dir.as_deref().map(crate::json::string)),
        ("alias", args.alias.as_deref().map(crate::json::string)),
        (
            "registries",
            Some(format!("[{}]", registries.collect::<Vec<_>>().join(", "))),
        ),
    ]);
    crate::client::module(root, &["cli", "vendor.js"], "__jsrexVendor", &options)
}

fn parse_registry(value: &str) -> Result<String, String> {
    let (name, url) = value
        .split_once('=')
        .ok_or_else(|| format!("`--registry` needs NAME=URL, got `{value}`"))?;
    if name.is_empty() || url.is_empty() {
        return Err(format!("`--registry` needs NAME=URL, got `{value}`"));
    }
    Ok(value.to_string())
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Add => "add",
        Mode::Remove => "remove",
    }
}
