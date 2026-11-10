//! `jsrex mcp` — the Model Context Protocol server bootstrap.
//!
//! The Rust side only resolves paths and hands them to `js/rt/mcp/main.js`
//! through one global. The protocol, the tools and the CDP client are JS.

use std::path::{Path, PathBuf};

use crate::json;
use crate::registry::parse::Parsed;

/// A parsed `jsrex mcp` invocation.
pub struct Args {
    dir: Option<PathBuf>,
}

pub fn from_parsed(parsed: Parsed) -> Result<Args, String> {
    Ok(Args {
        dir: parsed.value("dir").map(PathBuf::from),
    })
}

pub fn module(root: &Path, args: &Args) -> Result<String, String> {
    let bin = std::env::current_exe()
        .map_err(|error| format!("cannot locate the jsrex binary: {error}"))?;
    let cwd = match &args.dir {
        Some(dir) => std::fs::canonicalize(dir)
            .map_err(|error| format!("cannot resolve `{}`: {error}", dir.display()))?,
        None => std::env::current_dir().map_err(|error| format!("cannot read the cwd: {error}"))?,
    };
    let options = json::object(&[
        ("root", Some(json::string(&root.to_string_lossy()))),
        ("bin", Some(json::string(&bin.to_string_lossy()))),
        ("cwd", Some(json::string(&cwd.to_string_lossy()))),
        ("version", Some(json::string(env!("CARGO_PKG_VERSION")))),
    ]);
    crate::client::module(root, &["mcp", "main.js"], "__jsrexMcp", &options)
}
