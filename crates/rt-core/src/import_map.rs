//! The `importmap.json` parser and lookup.
//!
//! Entries are `(specifier, target)` pairs. Exact matches win; otherwise the
//! longest entry ending in `/` that prefixes the specifier is used, and the
//! unmatched remainder is appended to the target (the `…/` prefix rule from the
//! HTML import-map spec).
//!
//! Targets are anchored to the map's own directory when it is parsed, so a
//! module in a subdirectory resolves `"pkg"` exactly like one at the root. Only
//! `imports` is part of the frozen v0 schema; any other top-level key is an
//! error rather than being silently ignored.

use std::fmt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::loader::{has_scheme, normalize, path_to_file_url};

/// The on-disk import map name, resolved against a runtime or bundle root.
pub const IMPORT_MAP_FILE: &str = "importmap.json";

/// A failure reading or parsing an `importmap.json`.
#[derive(Debug)]
pub enum ImportMapError {
    /// The map file could not be read.
    Read(PathBuf, std::io::Error),
    /// The map is not valid JSON.
    Json(String),
    /// The top-level shape is wrong (not an object, missing `imports`, …).
    Shape(String),
    /// A key this runtime deliberately does not implement (for example `scopes`).
    Unsupported(String),
    /// A single entry is malformed.
    Entry { specifier: String, message: String },
}

impl fmt::Display for ImportMapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportMapError::Read(path, error) => {
                write!(f, "cannot read import map {}: {error}", path.display())
            }
            ImportMapError::Json(message) => write!(f, "import map is not valid JSON: {message}"),
            ImportMapError::Shape(message) => write!(f, "invalid import map: {message}"),
            ImportMapError::Unsupported(key) => {
                write!(f, "import map key `{key}` is not supported")
            }
            ImportMapError::Entry { specifier, message } => {
                write!(f, "invalid import map entry `{specifier}`: {message}")
            }
        }
    }
}

impl std::error::Error for ImportMapError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImportMapError::Read(_, error) => Some(error),
            _ => None,
        }
    }
}

/// A minimal, spec-shaped import map.
#[derive(Debug, Default, Clone)]
pub struct ImportMap {
    entries: Vec<(String, String)>,
}

impl ImportMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse a spec-shaped `imports` map, anchoring every relative target to
    /// `base` (the directory holding the map).
    pub fn from_json(text: &str, base: &Path) -> Result<Self, ImportMapError> {
        let value: Value =
            serde_json::from_str(text).map_err(|e| ImportMapError::Json(e.to_string()))?;
        let object = value.as_object().ok_or_else(|| {
            ImportMapError::Shape("top-level value must be an object".to_string())
        })?;
        for key in object.keys() {
            if key != "imports" {
                return Err(ImportMapError::Unsupported(key.clone()));
            }
        }
        let imports = object
            .get("imports")
            .ok_or_else(|| ImportMapError::Shape("`imports` is required".to_string()))?
            .as_object()
            .ok_or_else(|| ImportMapError::Shape("`imports` must be an object".to_string()))?;
        let mut map = Self::new();
        for (specifier, target) in imports {
            let target = target
                .as_str()
                .ok_or_else(|| entry_error(specifier, "target must be a string"))?;
            map.insert_entry(base, specifier, target)?;
        }
        Ok(map)
    }

    /// Read and parse an import map file.
    pub fn from_file(path: &Path) -> Result<Self, ImportMapError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| ImportMapError::Read(path.to_path_buf(), e))?;
        Self::from_json(&text, map_base(path))
    }

    /// Read `path` if it exists; a missing map is an empty map.
    pub fn load_if_exists(path: &Path) -> Result<Self, ImportMapError> {
        match Self::from_file(path) {
            Ok(map) => Ok(map),
            Err(ImportMapError::Read(_, error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Self::new())
            }
            Err(error) => Err(error),
        }
    }

    /// Read `<root>/importmap.json` if it exists.
    pub fn load_root(root: &Path) -> Result<Self, ImportMapError> {
        Self::load_if_exists(&root.join(IMPORT_MAP_FILE))
    }

    /// Add or replace a mapping. The target is used as-is; use [`from_json`] for
    /// base-relative targets.
    ///
    /// [`from_json`]: ImportMap::from_json
    pub fn insert(&mut self, specifier: impl Into<String>, target: impl Into<String>) {
        let specifier = specifier.into();
        let target = target.into();
        if let Some(slot) = self.entries.iter_mut().find(|(from, _)| *from == specifier) {
            slot.1 = target;
        } else {
            self.entries.push((specifier, target));
        }
    }

    fn insert_entry(
        &mut self,
        base: &Path,
        specifier: &str,
        target: &str,
    ) -> Result<(), ImportMapError> {
        validate_key(specifier)?;
        if target.is_empty() {
            return Err(entry_error(specifier, "target must not be empty"));
        }
        let anchored = anchor_target(base, target, specifier.ends_with('/'))
            .map_err(|message| entry_error(specifier, &message))?;
        self.insert(specifier, anchored);
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Resolve `specifier` through the map, if an entry applies.
    pub fn resolve(&self, specifier: &str) -> Option<String> {
        if let Some((_, to)) = self.entries.iter().find(|(from, _)| from == specifier) {
            return Some(to.clone());
        }
        let mut best: Option<(&str, &str)> = None;
        for (from, to) in &self.entries {
            if from.ends_with('/') && specifier.starts_with(from.as_str()) {
                if best.is_none_or(|(prev, _)| from.len() > prev.len()) {
                    best = Some((from.as_str(), to.as_str()));
                }
            }
        }
        best.map(|(from, to)| format!("{to}{}", &specifier[from.len()..]))
    }
}

fn map_base(path: &Path) -> &Path {
    path.parent().unwrap_or_else(|| Path::new("."))
}

fn entry_error(specifier: &str, message: &str) -> ImportMapError {
    ImportMapError::Entry {
        specifier: specifier.to_string(),
        message: message.to_string(),
    }
}

fn validate_key(specifier: &str) -> Result<(), ImportMapError> {
    if specifier.is_empty() {
        return Err(entry_error(specifier, "specifier must not be empty"));
    }
    let url_like = has_scheme(specifier)
        || specifier.starts_with('/')
        || specifier.starts_with("./")
        || specifier.starts_with("../");
    if url_like {
        return Err(entry_error(specifier, "keys must be bare specifiers"));
    }
    Ok(())
}

fn anchor_target(base: &Path, target: &str, prefix: bool) -> Result<String, String> {
    if target.starts_with("//") {
        return Err("protocol-relative targets are not supported".to_string());
    }
    if prefix && !target.ends_with('/') {
        return Err("a prefix target must end with `/`".to_string());
    }
    if has_scheme(target) {
        return Ok(target.to_string());
    }
    let path = if target.starts_with('/') {
        PathBuf::from(target)
    } else {
        base.join(target)
    };
    let mut url = path_to_file_url(&normalize(&path));
    if prefix && !url.ends_with('/') {
        url.push('/');
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve_specifier;

    #[test]
    fn map_targets_anchor_to_the_map_base() {
        let text = r#"{
            "imports": {
                "preact": "./vendor/preact.mjs",
                "@scope/pkg": "vendor/pkg.mjs",
                "pkg/": "./vendor/pkg/"
            }
        }"#;
        let map = ImportMap::from_json(text, Path::new("/bundle")).unwrap();
        let referrer = "file:///bundle/src/ui/page.js";

        assert_eq!(
            resolve_specifier(Path::new("/repo"), &map, "preact", referrer).unwrap(),
            "file:///bundle/vendor/preact.mjs"
        );
        assert_eq!(
            resolve_specifier(Path::new("/repo"), &map, "@scope/pkg", referrer).unwrap(),
            "file:///bundle/vendor/pkg.mjs"
        );
        assert_eq!(
            resolve_specifier(Path::new("/repo"), &map, "pkg/add.js", referrer).unwrap(),
            "file:///bundle/vendor/pkg/add.js"
        );
    }

    #[test]
    fn map_keeps_absolute_url_targets() {
        let text = r#"{"imports":{"pkg":"https://cdn.example/pkg.js"}}"#;
        let map = ImportMap::from_json(text, Path::new("/bundle")).unwrap();
        assert_eq!(
            resolve_specifier(Path::new("/repo"), &map, "pkg", "file:///bundle/a.js").unwrap(),
            "https://cdn.example/pkg.js"
        );
    }

    #[test]
    fn map_rejects_unsupported_keys() {
        let error = ImportMap::from_json(r#"{"scopes":{}}"#, Path::new("/bundle")).unwrap_err();
        assert!(matches!(error, ImportMapError::Unsupported(key) if key == "scopes"));
    }

    #[test]
    fn map_requires_imports() {
        let error = ImportMap::from_json("{}", Path::new("/bundle")).unwrap_err();
        assert!(matches!(error, ImportMapError::Shape(_)));
    }

    #[test]
    fn map_rejects_url_like_keys_and_bad_prefix_targets() {
        let url_like =
            ImportMap::from_json(r#"{"imports":{"./x":"./x.js"}}"#, Path::new("/bundle"))
                .unwrap_err();
        assert!(matches!(url_like, ImportMapError::Entry { .. }));

        let prefix = ImportMap::from_json(
            r#"{"imports":{"pkg/":"./vendor/pkg"}}"#,
            Path::new("/bundle"),
        )
        .unwrap_err();
        assert!(matches!(prefix, ImportMapError::Entry { .. }));
    }

    #[test]
    fn missing_map_is_empty() {
        let map = ImportMap::load_if_exists(Path::new("/nonexistent/importmap.json")).unwrap();
        assert!(map.is_empty());
    }
}
