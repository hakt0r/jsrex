//! The on-disk module manifest: which `rt:` modules an installation carries.
//!
//! Line-oriented with no JSON dependency, so a missing or hand-edited manifest
//! yields a readable error rather than a parser stack. Rendering sorts entries
//! because releases must be reproducible byte for byte.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The manifest file name inside a modules directory.
pub const MANIFEST_FILE: &str = "modules.manifest";

const HEADER: &str = "# jsrex modules v1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub specifier: String,
    pub path: String,
    pub sha256: String,
}

impl Entry {
    pub fn new(
        specifier: impl Into<String>,
        path: impl Into<String>,
        sha256: impl Into<String>,
    ) -> Self {
        Self {
            specifier: specifier.into(),
            path: path.into(),
            sha256: sha256.into(),
        }
    }
}

/// A specifier that stands for several modules, e.g. `rt:http` for the client
/// and server halves. It has no `.so` of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub members: Vec<String>,
}

impl Package {
    pub fn new(name: impl Into<String>, members: Vec<String>) -> Self {
        Self {
            name: name.into(),
            members,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub build_id: String,
    pub entries: Vec<Entry>,
    pub packages: Vec<Package>,
}

impl Manifest {
    pub fn new(build_id: impl Into<String>) -> Self {
        Self {
            build_id: build_id.into(),
            entries: Vec::new(),
            packages: Vec::new(),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut build_id = None;
        let mut entries = Vec::new();
        let mut packages = Vec::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fields = line.split_whitespace();
            let first = fields.next().unwrap_or_default();
            if first == "build" {
                build_id = fields.next().map(str::to_string);
                continue;
            }
            if first == "package" {
                packages.push(parse_package(number, fields)?);
                continue;
            }
            let path = fields.next().ok_or_else(|| bad(number, "missing path"))?;
            let sha256 = fields.next().ok_or_else(|| bad(number, "missing hash"))?;
            if !first.starts_with("rt:") {
                return Err(bad(number, "module specifier must start with `rt:`"));
            }
            entries.push(Entry::new(first, path, sha256));
        }
        let build_id = build_id.ok_or_else(|| "manifest has no `build` line".to_string())?;
        Ok(Self {
            build_id,
            entries,
            packages,
        })
    }

    pub fn render(&self) -> String {
        let mut entries = self.entries.clone();
        entries.sort_by(|left, right| left.specifier.cmp(&right.specifier));
        let mut packages = self.packages.clone();
        packages.sort_by(|left, right| left.name.cmp(&right.name));
        let mut text = String::new();
        text.push_str(HEADER);
        text.push('\n');
        text.push_str(&format!("build {}\n", self.build_id));
        for package in packages {
            text.push_str(&format!(
                "package {} {}\n",
                package.name,
                package.members.join(" ")
            ));
        }
        for entry in entries {
            text.push_str(&format!(
                "{} {} {}\n",
                entry.specifier,
                file_name(&entry.path),
                entry.sha256
            ));
        }
        text
    }

    pub fn read(path: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(path)?;
        Self::parse(&text).map_err(io::Error::other)
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let temporary = temporary_path(path);
        fs::write(&temporary, self.render())?;
        fs::rename(&temporary, path)
    }

    pub fn upsert(&mut self, entry: Entry) {
        match self.get_mut(&entry.specifier) {
            Some(existing) => *existing = entry,
            None => self.entries.push(entry),
        }
    }

    pub fn remove(&mut self, specifier: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.specifier != specifier);
        self.entries.len() != before
    }

    pub fn get(&self, specifier: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.specifier == specifier)
    }

    pub fn package(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|package| package.name == name)
    }

    /// Every concrete specifier this manifest provides, sorted.
    pub fn specifiers(&self) -> Vec<String> {
        let mut specs: Vec<String> = self
            .entries
            .iter()
            .map(|entry| entry.specifier.clone())
            .collect();
        specs.sort();
        specs.dedup();
        specs
    }

    /// Resolve `spec` to the concrete modules it names. `rt:all` means every
    /// module the manifest carries; a `package` line expands recursively.
    pub fn expand(&self, spec: &str) -> Result<Vec<String>, String> {
        self.expand_into(spec, &mut Vec::new())
    }

    fn expand_into(&self, spec: &str, seen: &mut Vec<String>) -> Result<Vec<String>, String> {
        if spec == ALL_SPECIFIER {
            return Ok(self.specifiers());
        }
        if seen.iter().any(|name| name == spec) {
            return Err(format!("manifest package cycle at {spec}"));
        }
        let Some(package) = self.package(spec) else {
            self.entry(spec)?;
            return Ok(vec![spec.to_string()]);
        };
        seen.push(spec.to_string());
        let mut specs = Vec::new();
        for member in &package.members {
            specs.extend(self.expand_into(member, seen)?);
        }
        seen.pop();
        Ok(specs)
    }

    fn entry(&self, spec: &str) -> Result<&Entry, String> {
        self.get(spec)
            .ok_or_else(|| format!("{spec} is not provided by this module source"))
    }

    fn get_mut(&mut self, specifier: &str) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.specifier == specifier)
    }
}

/// The install-time meta specifier: every module a source provides.
pub const ALL_SPECIFIER: &str = "rt:all";

fn parse_package<'a>(
    number: usize,
    fields: impl Iterator<Item = &'a str>,
) -> Result<Package, String> {
    let fields: Vec<&str> = fields.collect();
    let (name, members) = fields
        .split_first()
        .ok_or_else(|| bad(number, "missing package name"))?;
    if members.is_empty() {
        return Err(bad(number, "package has no members"));
    }
    if !name.starts_with("rt:") {
        return Err(bad(number, "package name must start with `rt:`"));
    }
    Ok(Package::new(
        *name,
        members.iter().map(|member| (*member).to_string()).collect(),
    ))
}

/// A manifest path is relative to its directory and rendered by file name, so a
/// release staged on one machine keeps working after it moves.
pub fn file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
}

pub fn manifest_path(dir: &Path) -> PathBuf {
    dir.join(MANIFEST_FILE)
}

fn temporary_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

fn bad(line: usize, reason: &str) -> String {
    format!("manifest line {}: {reason}", line + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_sorts() {
        let mut manifest = Manifest::new("abc123");
        manifest.upsert(Entry::new("rt:secrets", "librt_secrets.so", "11"));
        manifest.upsert(Entry::new("rt:gpu", "librt_gpu.so", "22"));
        let text = manifest.render();
        assert!(text.starts_with("# jsrex modules v1\nbuild abc123\n"));
        assert!(text.contains("rt:gpu librt_gpu.so 22\nrt:secrets"));
        assert_eq!(Manifest::parse(&text).unwrap().render(), manifest.render());
    }

    #[test]
    fn round_trips_packages() {
        let mut manifest = Manifest::new("abc123");
        manifest.upsert(Entry::new("rt:http/client", "librt_http_client.so", "11"));
        manifest.upsert(Entry::new("rt:http/server", "librt_http_server.so", "22"));
        manifest.packages.push(Package::new(
            "rt:http",
            vec!["rt:http/client".to_string(), "rt:http/server".to_string()],
        ));
        let text = manifest.render();
        assert!(text.contains("package rt:http rt:http/client rt:http/server\n"));
        let parsed = Manifest::parse(&text).unwrap();
        assert_eq!(
            parsed
                .package("rt:http")
                .map(|package| package.members.len()),
            Some(2)
        );
        assert_eq!(parsed.specifiers(), ["rt:http/client", "rt:http/server"]);
        assert_eq!(
            parsed.expand("rt:http").unwrap(),
            ["rt:http/client", "rt:http/server"]
        );
        assert_eq!(
            parsed.expand(ALL_SPECIFIER).unwrap(),
            ["rt:http/client", "rt:http/server"]
        );
        assert!(parsed.expand("rt:absent").is_err());
    }

    #[test]
    fn rejects_unknown_scheme_and_missing_build() {
        assert!(Manifest::parse("npm:x a.so 11\n").is_err());
        assert!(Manifest::parse("build abc\n").unwrap().entries.is_empty());
        assert!(Manifest::parse("# only\n").is_err());
    }

    #[test]
    fn renders_only_the_file_name() {
        let entry = Entry::new("rt:gpu", "modules/sub/librt_gpu.so", "33");
        assert_eq!(file_name(&entry.path), "librt_gpu.so");
    }

    #[test]
    fn remove_and_get() {
        let mut manifest = Manifest::new("b");
        manifest.upsert(Entry::new("rt:a", "a.so", "1"));
        assert!(manifest.get("rt:a").is_some());
        assert!(manifest.remove("rt:a"));
        assert!(!manifest.remove("rt:a"));
        assert!(manifest.get("rt:a").is_none());
    }
}
