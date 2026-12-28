//! Per-file native module plans.
//!
//! A worker must register every op before the runtime evaluates, and loading the
//! whole installation costs about a second per process — `rt:gpui`, the GPU and
//! audio libs are most of it. `rt:web` stays always-on because boot publishes
//! `crypto` as a global that any file may use; every other installed module is
//! loaded only when the file's source graph names one of its ops or globals. A
//! specifier this build does not recognise is always loaded, so an unknown
//! module keeps working.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rt_core::ImportMap;

use super::sources;

const MANIFEST: &str = "modules.manifest";
const ALWAYS: &[&str] = &["rt:web"];
const MARKERS: &[(&str, &[&str])] = &[
    ("rt:audio", &["op_audio_", "AudioContext"]),
    ("rt:auth", &["op_auth_"]),
    ("rt:demo", &["op_demo_"]),
    ("rt:desktop", &["op_os_clipboard_"]),
    ("rt:dev", &["op_core_dev_"]),
    ("rt:fcgi", &["op_fcgi_"]),
    ("rt:ffi", &["op_ffi_"]),
    ("rt:gfx", &["op_gfx_", "rt:gfx"]),
    ("rt:gpui", &["op_gpui_"]),
    ("rt:gpu", &["op_gpu_", "navigator.gpu"]),
    ("rt:secrets", &["op_secret_"]),
    ("rt:systemd", &["op_systemd_"]),
    ("rt:tokenize", &["op_core_tokenize_"]),
    ("rt:ui", &["op_ui_"]),
    ("rt:ui/webview", &["op_ui_webview_"]),
];

pub(crate) struct Plans {
    dirs: Vec<Option<PathBuf>>,
    cache: HashMap<Vec<String>, PathBuf>,
    root: Option<PathBuf>,
}

impl Plans {
    pub(crate) fn prepare(files: &[PathBuf], all: bool) -> Self {
        let mut plans = Self::empty(files.len());
        if all {
            return plans;
        }
        let Some(installation) = Installation::read() else {
            return plans;
        };
        let Ok((root, _)) = crate::resolve_root() else {
            return plans;
        };
        let Ok(import_map) = ImportMap::load_root(&root) else {
            return plans;
        };
        for (index, kept) in keeps(files, &root, &import_map, &installation)
            .into_iter()
            .enumerate()
        {
            let Some(kept) = kept else { continue };
            plans.dirs[index] = plans.dir_for(&kept, &installation);
        }
        plans
    }

    pub(crate) fn env(&self, index: usize) -> Option<&Path> {
        self.dirs.get(index).and_then(Option::as_deref)
    }

    fn empty(count: usize) -> Self {
        Self {
            dirs: vec![None; count],
            cache: HashMap::new(),
            root: None,
        }
    }

    fn dir_for(&mut self, kept: &[String], installation: &Installation) -> Option<PathBuf> {
        if let Some(dir) = self.cache.get(kept) {
            return Some(dir.clone());
        }
        let root = self.root.get_or_insert_with(temp_root);
        let dir = root.join(format!("plan-{}", self.cache.len()));
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(dir.join(MANIFEST), installation.filter(kept)).ok()?;
        for entry in installation.kept(kept) {
            link(&installation.dir.join(&entry.file), &dir.join(&entry.file))?;
        }
        self.cache.insert(kept.to_vec(), dir.clone());
        Some(dir)
    }
}

impl Drop for Plans {
    fn drop(&mut self) {
        if let Some(root) = &self.root {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

fn temp_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!("jsrex-test-modules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn link(source: &Path, dest: &Path) -> Option<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(source, dest).ok()?;
    #[cfg(not(unix))]
    std::fs::copy(source, dest).ok()?;
    Some(())
}

fn keeps(
    files: &[PathBuf],
    root: &Path,
    import_map: &ImportMap,
    installation: &Installation,
) -> Vec<Option<Vec<String>>> {
    let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
    let chunk = files.len().div_ceil(threads).max(1);
    let parts: Vec<Vec<Option<Vec<String>>>> = std::thread::scope(|scope| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|slice| {
                scope.spawn(move || {
                    let graph = sources::Graph::new(root, import_map);
                    slice
                        .iter()
                        .map(|file| kept(&graph.reach(file), installation))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });
    let merged: Vec<Option<Vec<String>>> = parts.into_iter().flatten().collect();
    match merged.len() == files.len() {
        true => merged,
        false => vec![None; files.len()],
    }
}

fn kept(reach: &sources::Reach, installation: &Installation) -> Option<Vec<String>> {
    if reach.unknown {
        return None;
    }
    let mut kept: Vec<String> = installation
        .entries
        .iter()
        .filter(|entry| wanted(&entry.specifier, &reach.sources))
        .map(|entry| entry.specifier.clone())
        .collect();
    kept.sort();
    (kept.len() < installation.entries.len()).then_some(kept)
}

fn wanted(specifier: &str, sources: &str) -> bool {
    if ALWAYS.contains(&specifier) {
        return true;
    }
    match MARKERS.iter().find(|(name, _)| *name == specifier) {
        Some((_, markers)) => markers.iter().any(|marker| sources.contains(marker)),
        None => true,
    }
}

struct Installation {
    dir: PathBuf,
    header: String,
    entries: Vec<Entry>,
}

struct Entry {
    specifier: String,
    file: String,
    line: String,
}

impl Installation {
    fn read() -> Option<Self> {
        let dir = modules_dir()?;
        let text = std::fs::read_to_string(dir.join(MANIFEST)).ok()?;
        let mut installation = Self {
            dir,
            header: String::new(),
            entries: Vec::new(),
        };
        for line in text.lines() {
            if !line.starts_with("rt:") {
                installation.header.push_str(line);
                installation.header.push('\n');
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(specifier), Some(file)) = (parts.next(), parts.next()) else {
                continue;
            };
            installation.entries.push(Entry {
                specifier: specifier.to_string(),
                file: file.to_string(),
                line: line.to_string(),
            });
        }
        Some(installation)
    }

    fn kept<'a>(&'a self, kept: &'a [String]) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries
            .iter()
            .filter(move |entry| kept.binary_search(&entry.specifier).is_ok())
    }

    fn filter(&self, kept: &[String]) -> String {
        let entries: String = self
            .kept(kept)
            .map(|entry| format!("{}\n", entry.line))
            .collect();
        format!("{}{entries}", self.header)
    }
}

fn modules_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("JSREX_MODULES") {
        return Some(PathBuf::from(dir));
    }
    Some(std::env::current_exe().ok()?.parent()?.join("modules"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_globals_and_unknown_modules_are_always_loaded() {
        assert!(wanted("rt:web", ""));
        assert!(!wanted("rt:gpui", ""));
        assert!(!wanted("rt:gpui", "const x = 1"));
        assert!(wanted("rt:gpui", "ops.op_gpui_open(id)"));
        assert!(!wanted("rt:gpu", "const x = 1"));
        assert!(wanted("rt:gpu", "navigator.gpu.requestAdapter()"));
        assert!(!wanted("rt:audio", "const x = 1"));
        assert!(wanted("rt:audio", "new AudioContext()"));
        assert!(wanted("rt:private", ""));
    }
}
