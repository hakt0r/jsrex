//! The JS-bootstrap seam: a CLI command hands its options to a module under
//! `js/rt/cli/` through one global and lets the runtime do the work.

use std::path::Path;

/// Render a module that publishes `options` on `global` and imports `module`.
pub fn module(root: &Path, module: &[&str], global: &str, options: &str) -> Result<String, String> {
    let path = module
        .iter()
        .fold(root.join("js").join("rt"), |path, part| path.join(part));
    Ok(format!(
        "globalThis.{global} = {options};\nawait import({});\n",
        crate::json::string(&module_url(&path))
    ))
}

/// A `file:` URL for a built-in module: canonical in a checkout, synthetic when
/// the module is served from the embedded table.
fn module_url(path: &Path) -> String {
    match std::fs::canonicalize(path) {
        Ok(path) => rt_core::path_to_file_url(&path),
        Err(_) => rt_core::path_to_file_url(path),
    }
}
