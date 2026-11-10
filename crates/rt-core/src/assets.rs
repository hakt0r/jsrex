//! Module sources compiled into the binary.
//!
//! The runtime resolves `rt:` modules and their relative imports to `file:`
//! URLs under its root. When the root is a real checkout those URLs are read
//! from disk; when the root is the synthetic [`EMBEDDED_ROOT`] the loader looks
//! the path up in this table instead. A shipped binary therefore carries its
//! built-in modules and needs no `js/` or `vendor/` directory at runtime.

use std::path::Path;

/// The root a release binary resolves its embedded modules against. It never
/// exists on disk; it only gives the loader a stable URL base.
pub const EMBEDDED_ROOT: &str = "/__jsrex__";

/// A static table of `(root-relative path, source)` pairs plus an optional
/// table of byte entries (a compiled bundle).
///
/// `Copy` and allocation-free, so it can be handed to every runtime (including
/// workers) by value.
#[derive(Clone, Copy, Default)]
pub struct Assets {
    entries: &'static [(&'static str, &'static str)],
    extra: &'static [(&'static str, &'static [u8])],
}

impl Assets {
    /// No embedded sources: every module comes from disk or the network.
    pub const EMPTY: Assets = Assets {
        entries: &[],
        extra: &[],
    };

    /// Wrap a table generated at build time.
    pub const fn new(entries: &'static [(&'static str, &'static str)]) -> Self {
        Self {
            entries,
            extra: &[],
        }
    }

    /// Add byte entries, as a compiled bundle does.
    pub const fn with_extra(mut self, extra: &'static [(&'static str, &'static [u8])]) -> Self {
        self.extra = extra;
        self
    }

    /// The compiled-in bytes for `path`, resolved relative to `root`.
    pub fn get_bytes(&self, root: &Path, path: &Path) -> Option<&'static [u8]> {
        let key = path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
        self.bytes(&key)
    }

    /// The compiled-in source for `path`, resolved relative to `root`.
    pub fn get(&self, root: &Path, path: &Path) -> Option<&'static str> {
        self.get_bytes(root, path).and_then(as_str)
    }

    /// The compiled-in source for a root-relative key (`js/rt/std.js`).
    pub fn source(&self, key: &str) -> Option<&'static str> {
        self.bytes(key).and_then(as_str)
    }

    /// The compiled-in bytes for a root-relative key (`js/rt/std.js`).
    pub fn bytes(&self, key: &str) -> Option<&'static [u8]> {
        if let Some((_, source)) = self.entries.iter().find(|(path, _)| *path == key) {
            return Some(source.as_bytes());
        }
        self.extra
            .iter()
            .find(|(path, _)| *path == key)
            .map(|(_, bytes)| *bytes)
    }
}

fn as_str(bytes: &'static [u8]) -> Option<&'static str> {
    std::str::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    static TABLE: &[(&str, &str)] = &[("js/rt/std.js", "export const ok = 1")];

    #[test]
    fn looks_up_root_relative_sources() {
        let assets = Assets::new(TABLE);
        let root = Path::new(EMBEDDED_ROOT);

        assert_eq!(assets.source("js/rt/std.js"), Some("export const ok = 1"));
        assert_eq!(
            assets.get(root, &root.join("js/rt/std.js")),
            Some("export const ok = 1")
        );
        assert_eq!(assets.get(root, &root.join("js/rt/nope.js")), None);
        assert_eq!(
            assets.get(Path::new("/elsewhere"), &root.join("js/rt/std.js")),
            None
        );
    }

    #[test]
    fn default_is_empty() {
        assert_eq!(Assets::default().source("js/rt/std.js"), None);
    }

    #[test]
    fn byte_entries_are_served_too() {
        static EXTRA: &[(&str, &[u8])] = &[("app/main.mjs", b"export {}")];
        let assets = Assets::EMPTY.with_extra(EXTRA);
        let root = Path::new(EMBEDDED_ROOT);

        assert_eq!(assets.source("app/main.mjs"), Some("export {}"));
        assert_eq!(
            assets.get_bytes(root, &root.join("app/main.mjs")),
            Some(&b"export {}"[..])
        );
    }
}
