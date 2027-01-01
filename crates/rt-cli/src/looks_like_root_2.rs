use super::*;

/// Whether `root` is a jsrex checkout: it has the built-in modules and the
/// vendored packages they import.
pub(crate) fn looks_like_root(root: &Path) -> bool {
    root.join("js").join("rt").join("std.js").is_file() && root.join("vendor").is_dir()
}

/// The notional path of an in-memory entry module. It is never written: it
/// names the snippet for stack traces and resolves relative imports against
/// the current directory, the way `jsrex run ./x.js` would.
pub(crate) fn memory_entry() -> String {
    let dir = std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir());
    dir.join(".jsrex-entry.mjs").to_string_lossy().into_owned()
}
