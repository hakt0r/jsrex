//! The `rt:` scheme resolver.
//!
//! This module is pure Rust with no engine dependency, so it is compiled and
//! tested in the default (no-`engine`) build. The `engine` build's
//! `deno_core::ModuleLoader` is a thin wrapper that calls [`resolve_specifier`]
//! and reads the resolved `file:` URL off disk. The import map itself lives in
//! [`crate::import_map`].
//!
//! Resolution order, per `contracts.md` §3:
//!
//! 1. an import-map entry (exact, then longest `…/` prefix) remaps the specifier;
//! 2. `rt:signals` / `rt:std` map to `js/rt/*.js` under the project root;
//! 3. an absolute URL (`http:`/`https:`/`file:`/`data:`/…) is returned as-is;
//! 4. a relative specifier is resolved against the importing module's URL;
//! 5. anything else is an unknown bare specifier.
//!
//! Map targets are anchored to the map's own base directory when the map is
//! parsed, so a module in a subdirectory resolves `"pkg"` exactly like one at
//! the root. The on-disk map is `importmap.json` at the runtime (or bundle) root.

use std::fmt;
use std::path::{Component, Path, PathBuf};

pub use crate::import_map::ImportMap;
use crate::module_path;

/// The `rt:` scheme owned by this crate.
pub const RT_SCHEME: &str = "rt:";
/// The built-in test-runner scheme (`test:runner`).
pub const TEST_SCHEME: &str = "test:";

/// Failed to turn a specifier into an absolute module URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// `rt:<name>` is not one of the frozen built-in modules.
    UnknownRtSpecifier(String),
    /// `test:<name>` is not one of the built-in test modules.
    UnknownTestSpecifier(String),
    /// A bare specifier that is neither mapped nor a URL.
    UnknownBareSpecifier(String),
    /// A relative specifier with no usable base URL to resolve against.
    MissingReferrer(String),
    /// The base directory could not be recovered from the referrer URL.
    BadReferrer(String),
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::UnknownRtSpecifier(s) => write!(f, "unknown rt: specifier `{s}`"),
            ResolveError::UnknownTestSpecifier(s) => write!(f, "unknown test: specifier `{s}`"),
            ResolveError::UnknownBareSpecifier(s) => {
                write!(f, "unknown bare specifier `{s}` (not in the import map)")
            }
            ResolveError::MissingReferrer(s) => {
                write!(
                    f,
                    "relative specifier `{s}` has no referrer to resolve against"
                )
            }
            ResolveError::BadReferrer(s) => write!(f, "cannot derive a base path from `{s}`"),
        }
    }
}

impl std::error::Error for ResolveError {}

/// Resolve `specifier` against `referrer` into an absolute module URL.
///
/// `referrer` is the URL of the importing module, or `""` for a main module
/// (in which case a path-like specifier is taken as relative to `root`).
pub fn resolve_specifier(
    root: &Path,
    import_map: &ImportMap,
    specifier: &str,
    referrer: &str,
) -> Result<String, ResolveError> {
    let mapped = import_map.resolve(specifier);
    let spec = mapped.as_deref().unwrap_or(specifier);
    resolve_absolute(root, spec, referrer)
}

fn resolve_absolute(root: &Path, spec: &str, referrer: &str) -> Result<String, ResolveError> {
    // 2. built-in `rt:` and `test:` modules.
    if spec.starts_with(RT_SCHEME) {
        let rel =
            module_path(spec).ok_or_else(|| ResolveError::UnknownRtSpecifier(spec.to_string()))?;
        return Ok(path_to_file_url(&normalize(&root.join(rel))));
    }
    if spec.starts_with(TEST_SCHEME) {
        let rel = module_path(spec)
            .ok_or_else(|| ResolveError::UnknownTestSpecifier(spec.to_string()))?;
        return Ok(path_to_file_url(&normalize(&root.join(rel))));
    }

    // 3. already-absolute URLs pass through untouched.
    if has_scheme(spec) {
        return Ok(spec.to_string());
    }

    // 4. a relative specifier joins the importing module's URL, so imports
    //    inside a remotely-fetched module resolve against that remote URL.
    if is_relative(spec) {
        if let Some(joined) = join_remote(referrer, spec) {
            return Ok(joined);
        }
    }

    // 5. path-like or bare specifiers.
    if spec.starts_with('/') {
        // An absolute filesystem path (`/tmp/app.mjs`).
        return Ok(path_to_file_url(&normalize(Path::new(spec))));
    }

    let base: PathBuf = if spec.starts_with("./") || spec.starts_with("../") {
        referrer_dir(referrer)?
    } else if referrer.is_empty() {
        // A main module given as a root-relative path.
        root.to_path_buf()
    } else {
        return Err(ResolveError::UnknownBareSpecifier(spec.to_string()));
    };

    Ok(path_to_file_url(&normalize(&base.join(spec))))
}

/// Whether `s` begins with a `scheme:` per RFC 3986.
pub fn has_scheme(s: &str) -> bool {
    let Some(colon) = s.find(':') else {
        return false;
    };
    if colon == 0 {
        return false;
    }
    let scheme = &s[..colon];
    let mut chars = scheme.chars();
    let first = chars.next().expect("non-empty");
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
}

fn is_relative(spec: &str) -> bool {
    spec.starts_with("./") || spec.starts_with("../") || spec.starts_with('/')
}

/// Join a relative `spec` against a `referrer` that is itself an `http(s)` URL,
/// per RFC 3986 §5.2. Returns `None` when the referrer is not remote (so file
/// resolution handles it).
fn join_remote(referrer: &str, spec: &str) -> Option<String> {
    let (scheme, authority, base_path) = split_remote(referrer)?;
    if spec.starts_with("//") {
        return Some(format!("{scheme}:{spec}"));
    }
    let (spec_path, suffix) = split_suffix(spec);
    let merged = if spec_path.starts_with('/') {
        spec_path.to_string()
    } else {
        format!("{}{spec_path}", parent_dir(base_path))
    };
    Some(format!(
        "{scheme}://{authority}{}{suffix}",
        normalize_url_path(&merged)
    ))
}

fn split_remote(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme, &rest[..end], &rest[end..]))
}

fn split_suffix(spec: &str) -> (&str, &str) {
    match spec.find(['?', '#']) {
        Some(at) => (&spec[..at], &spec[at..]),
        None => (spec, ""),
    }
}

fn parent_dir(path: &str) -> &str {
    match path.rfind('/') {
        Some(at) => &path[..=at],
        None => "/",
    }
}

fn normalize_url_path(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut out = format!("/{}", segments.join("/"));
    if path.ends_with('/') && !out.ends_with('/') {
        out.push('/');
    }
    out
}

/// Render an absolute filesystem path as a `file:` URL.
///
/// This is deliberately un-percent-encoded: jsrex paths are ASCII in practice,
/// and the engine path re-parses the result with the `url` crate.
pub fn path_to_file_url(path: &Path) -> String {
    let s = path.to_string_lossy();
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// Recover the filesystem path from a `file:` URL, if it is one.
pub fn file_url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // `file:///abs` yields `/abs`; `file://host/…` is not something we emit.
    if rest.starts_with('/') {
        Some(PathBuf::from(rest))
    } else {
        None
    }
}

fn referrer_dir(referrer: &str) -> Result<PathBuf, ResolveError> {
    if referrer.is_empty() {
        return Err(ResolveError::MissingReferrer(referrer.to_string()));
    }
    let path = file_url_to_path(referrer)
        .ok_or_else(|| ResolveError::BadReferrer(referrer.to_string()))?;
    path.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| ResolveError::BadReferrer(referrer.to_string()))
}

/// Lexically normalize a path: drop `.` and fold `..` without touching the disk.
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(spec: &str, referrer: &str) -> String {
        resolve_specifier(Path::new("/repo"), &ImportMap::new(), spec, referrer).unwrap()
    }

    #[test]
    fn relative_imports_join_a_remote_referrer() {
        let base = "https://cdn.example/lib/main.js";
        assert_eq!(resolve("./dep.js", base), "https://cdn.example/lib/dep.js");
        assert_eq!(resolve("../dep.js", base), "https://cdn.example/dep.js");
        assert_eq!(resolve("/root.js", base), "https://cdn.example/root.js");
        assert_eq!(
            resolve("./sub/mod.js", base),
            "https://cdn.example/lib/sub/mod.js"
        );
        assert_eq!(
            resolve("./dep.js?v=2", base),
            "https://cdn.example/lib/dep.js?v=2"
        );
    }

    #[test]
    fn file_relative_imports_are_unaffected() {
        let base = "file:///repo/js/rt/std.js";
        assert_eq!(
            resolve("./signals.js", base),
            "file:///repo/js/rt/signals.js"
        );
    }
}
