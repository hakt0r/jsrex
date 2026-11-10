//! Standalone bundles: files appended to a `jsrex` executable.
//!
//! A compiled program is the running binary plus one payload before a fixed
//! trailer. At startup the runtime reads its own tail, mounts the payload over
//! the embedded assets, and runs the recorded entry. Nothing is extracted and
//! the built-in `js/rt` + `vendor` table is reused as-is.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path};

use crate::graph::reachable;

const MAGIC: &[u8; 8] = b"JSRXBNDL";
const TRAILER: &[u8; 8] = b"JSRXCOMP";
// 2 added the binder markers tail.
const VERSION: u32 = 2;
const TRAILER_LEN: u64 = 16;
const SKIP: &[&str] = &[".git", ".jsrex", "node_modules", "target"];

#[derive(Clone, Debug)]
struct Entry {
    path: String,
    bytes: Vec<u8>,
}

/// A set of root-relative files plus the entry module that starts the program.
#[derive(Clone, Debug)]
pub struct Bundle {
    entry: String,
    import_map: Option<String>,
    entries: Vec<Entry>,
    /// Root-relative paths that travel without being imported (`rt:serve`).
    markers: Vec<String>,
}

impl Bundle {
    /// Start a bundle for `entry` (a root-relative virtual path).
    pub fn new(entry: impl Into<String>) -> io::Result<Self> {
        let entry = normalize(&entry.into())?;
        if entry.is_empty() {
            return Err(invalid("the entry path is empty"));
        }
        Ok(Self {
            entry,
            import_map: None,
            entries: Vec::new(),
            markers: Vec::new(),
        })
    }

    /// The recorded entry path.
    pub fn entry(&self) -> &str {
        &self.entry
    }

    /// Every embedded file as `(root-relative path, bytes)`.
    pub fn sources(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.entries
            .iter()
            .map(|entry| (entry.path.as_str(), entry.bytes.as_slice()))
    }

    /// The embedded import map, when one was captured.
    pub fn import_map(&self) -> Option<&str> {
        self.import_map.as_deref()
    }

    /// Keep a module that nothing imports: the marker that arms the compile
    /// binder. Its path is the specifier (`rt:serve`), resolved against the root.
    pub fn add_marker(&mut self, path: &str) -> io::Result<()> {
        self.markers.push(normalize(path)?);
        Ok(())
    }

    /// Whether `path` (root-relative) is a binder marker.
    pub fn is_marker(&self, path: &str) -> bool {
        self.markers.iter().any(|marker| marker == path)
    }

    /// Embed one file from memory (a blob).
    pub fn add_blob(&mut self, path: &str, bytes: impl Into<Vec<u8>>) -> io::Result<()> {
        let path = normalize(path)?;
        if path.is_empty() {
            return Err(invalid("a blob path is empty"));
        }
        let bytes = bytes.into();
        match self.entries.iter_mut().find(|entry| entry.path == path) {
            Some(entry) => entry.bytes = bytes,
            None => self.entries.push(Entry { path, bytes }),
        }
        Ok(())
    }

    /// Embed one file read from disk.
    pub fn add_file(&mut self, path: &str, file: impl AsRef<Path>) -> io::Result<()> {
        self.add_blob(path, fs::read(file)?)
    }

    /// Embed `dir` recursively under `prefix` (an empty prefix is the root).
    pub fn add_dir(&mut self, prefix: &str, dir: impl AsRef<Path>) -> io::Result<()> {
        let prefix = normalize(prefix)?;
        collect(&prefix, dir.as_ref(), &mut self.entries)
    }

    /// Drop every unreachable **module**. Vendored packages, the import map's
    /// world, and non-code assets stay: the scanner cannot see bare specifiers
    /// or runtime `readBlob`/`readFile` calls.
    pub fn retain_reachable(&mut self) {
        let keep = {
            let files: HashMap<&str, &[u8]> = self
                .entries
                .iter()
                .map(|entry| (entry.path.as_str(), entry.bytes.as_slice()))
                .collect();
            reachable(&files, &self.entry)
        };
        let markers = self.markers.clone();
        self.entries.retain(|entry| {
            keep.contains(&entry.path)
                || markers.contains(&entry.path)
                || entry.path.starts_with("vendor/")
                || !is_module(&entry.path)
        });
    }

    /// Record an import map for the compiled program.
    pub fn add_import_map(&mut self, text: impl Into<String>) {
        self.import_map = Some(text.into());
    }

    /// The output name used when the caller does not provide one.
    pub fn default_output(entry: &str) -> String {
        Path::new(entry)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("app")
            .to_string()
    }

    /// Drop one virtual path (used to exclude the output executable itself).
    pub fn remove(&mut self, path: &str) {
        let Ok(path) = normalize(path) else { return };
        self.entries.retain(|entry| entry.path != path);
    }

    /// Turn the files into a leaked asset table for the module loader.
    pub fn into_table(self) -> &'static [(&'static str, &'static [u8])] {
        leak(self.entries)
    }

    /// Encode the payload (without the trailer).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        put_str(&mut out, &self.entry);
        put_opt(&mut out, self.import_map.as_deref());
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for entry in &self.entries {
            put_str(&mut out, &entry.path);
            out.extend_from_slice(&(entry.bytes.len() as u64).to_le_bytes());
            out.extend_from_slice(&entry.bytes);
        }
        put_strs(&mut out, &self.markers);
        out
    }

    /// Decode a payload produced by [`Bundle::encode`].
    pub fn decode(payload: &[u8]) -> io::Result<Self> {
        let mut at = 0;
        let magic = take(payload, &mut at, MAGIC.len())?;
        if magic != MAGIC {
            return Err(invalid("not a jsrex bundle payload"));
        }
        let version = u32::from_le_bytes(
            take(payload, &mut at, 4)?
                .try_into()
                .map_err(|_| invalid("bad version"))?,
        );
        if version != VERSION {
            return Err(invalid("unsupported jsrex bundle version"));
        }
        let entry = take_str(payload, &mut at)?;
        let import_map = take_opt(payload, &mut at)?;
        let count = u32::from_le_bytes(
            take(payload, &mut at, 4)?
                .try_into()
                .map_err(|_| invalid("bad count"))?,
        );
        let mut entries = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let path = take_str(payload, &mut at)?;
            let len = u64::from_le_bytes(
                take(payload, &mut at, 8)?
                    .try_into()
                    .map_err(|_| invalid("bad length"))?,
            );
            let len = usize::try_from(len).map_err(|_| invalid("file is too large"))?;
            let bytes = take(payload, &mut at, len)?.to_vec();
            entries.push(Entry { path, bytes });
        }
        let markers = take_strs(payload, &mut at)?;
        if at != payload.len() {
            return Err(invalid("trailing bytes in a jsrex bundle"));
        }
        Ok(Self {
            entry,
            import_map,
            entries,
            markers,
        })
    }

    /// Append this bundle to a copy of `exe` at `out`.
    pub fn append_to(&self, exe: &Path, out: &Path) -> io::Result<()> {
        if exe == out {
            return Err(invalid("the output executable is the running executable"));
        }
        if out.exists() && fs::canonicalize(exe)? == fs::canonicalize(out)? {
            return Err(invalid("the output executable is the running executable"));
        }
        fs::copy(exe, out)?;
        let payload = self.encode();
        let mut file = OpenOptions::new().append(true).open(out)?;
        file.write_all(&payload)?;
        file.write_all(&(payload.len() as u64).to_le_bytes())?;
        file.write_all(TRAILER)?;
        Ok(())
    }

    /// Read a bundle from the tail of `path`, if one is present.
    pub fn read(path: &Path) -> io::Result<Option<Self>> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        if len < TRAILER_LEN + MAGIC.len() as u64 {
            return Ok(None);
        }
        file.seek(SeekFrom::End(-(TRAILER_LEN as i64)))?;
        let mut trailer = [0u8; TRAILER_LEN as usize];
        file.read_exact(&mut trailer)?;
        if &trailer[8..] != TRAILER {
            return Ok(None);
        }
        let size = u64::from_le_bytes(
            trailer[..8]
                .try_into()
                .map_err(|_| invalid("bad trailer"))?,
        );
        if size > len - TRAILER_LEN {
            return Err(invalid("bundle length exceeds the file"));
        }
        file.seek(SeekFrom::Start(len - TRAILER_LEN - size))?;
        let mut payload =
            vec![0u8; usize::try_from(size).map_err(|_| invalid("bundle is too large"))?];
        file.read_exact(&mut payload)?;
        Self::decode(&payload).map(Some)
    }

    /// Read the bundle appended to the running executable.
    pub fn read_current_exe() -> io::Result<Option<Self>> {
        Self::read(&std::env::current_exe()?)
    }
}

fn collect(prefix: &str, dir: &Path, out: &mut Vec<Entry>) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name();
        let name = name.to_string_lossy();
        if SKIP.contains(&name.as_ref()) {
            continue;
        }
        let path = item.path();
        // `metadata()` follows symlinks, so a linked directory is embedded as a tree. A link that cannot be
        // followed (dangling, or looping back to an ancestor) is skipped rather than failing the whole bundle.
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        let virtual_path = join(prefix, &name);
        if metadata.is_dir() {
            if visited(&path, dir) {
                continue;
            }
            collect(&virtual_path, &path, out)?;
        } else {
            out.push(Entry {
                path: virtual_path,
                bytes: fs::read(path)?,
            });
        }
    }
    Ok(())
}

fn visited(target: &Path, dir: &Path) -> bool {
    let Ok(real) = fs::canonicalize(target) else {
        return true;
    };
    dir.ancestors()
        .filter_map(|ancestor| fs::canonicalize(ancestor).ok())
        .any(|ancestor| ancestor == real)
}

fn is_module(path: &str) -> bool {
    matches!(
        Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str()),
        Some("js" | "mjs" | "jsx")
    )
}

fn normalize(path: &str) -> io::Result<String> {
    let trimmed = path.trim_start_matches('/');
    let mut parts = Vec::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(invalid("a bundle path cannot escape its root"))
            }
        }
    }
    Ok(parts.join("/"))
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

fn put_str(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as u32).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn put_strs(out: &mut Vec<u8>, values: &[String]) {
    out.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for value in values {
        put_str(out, value);
    }
}

fn take_strs(data: &[u8], at: &mut usize) -> io::Result<Vec<String>> {
    let count = take_u32(data, at)?;
    (0..count).map(|_| take_str(data, at)).collect()
}

fn put_opt(out: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(value) => {
            out.push(1);
            put_str(out, value);
        }
        None => out.push(0),
    }
}

fn take<'a>(data: &'a [u8], at: &mut usize, len: usize) -> io::Result<&'a [u8]> {
    let end = at
        .checked_add(len)
        .ok_or_else(|| invalid("bundle offset overflow"))?;
    let slice = data
        .get(*at..end)
        .ok_or_else(|| invalid("truncated bundle"))?;
    *at = end;
    Ok(slice)
}

fn take_u32(data: &[u8], at: &mut usize) -> io::Result<u32> {
    let bytes = take(data, at, 4)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().map_err(|_| invalid("bad u32"))?,
    ))
}

fn take_str(data: &[u8], at: &mut usize) -> io::Result<String> {
    let len = take_u32(data, at)? as usize;
    let bytes = take(data, at, len)?;
    String::from_utf8(bytes.to_vec()).map_err(|_| invalid("bundle path is not UTF-8"))
}

fn take_opt(data: &[u8], at: &mut usize) -> io::Result<Option<String>> {
    let flag = take(data, at, 1)?[0];
    match flag {
        0 => Ok(None),
        1 => take_str(data, at).map(Some),
        _ => Err(invalid("bad optional field")),
    }
}

fn leak(entries: Vec<Entry>) -> &'static [(&'static str, &'static [u8])] {
    let table: Vec<(&'static str, &'static [u8])> = entries
        .into_iter()
        .map(|entry| {
            let path: &'static str = Box::leak(entry.path.into_boxed_str());
            let bytes: &'static [u8] = Box::leak(entry.bytes.into_boxed_slice());
            (path, bytes)
        })
        .collect();
    Box::leak(table.into_boxed_slice())
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests;
