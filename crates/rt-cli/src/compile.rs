//! `jsrex compile` — append an application to a copy of the running binary.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rt_core::Bundle;

use crate::embedded::ASSETS;
use crate::registry::parse::Parsed;

/// `rt:std`'s `loadConfig` reads exactly this file from the program's root.
const CONFIG_FILE: &str = "config.json";
const CONFIG_DIR: &str = ".jsrex";
/// The binder marker: a bundle carrying `js/rt/serve.js` is a compiled program.
pub const MARKER: &str = "js/rt/serve.js";

pub struct Args {
    pub entry: String,
    pub out: Option<String>,
    pub root: Option<String>,
}

pub fn from_parsed(parsed: Parsed) -> Result<Args, String> {
    Ok(Args {
        entry: parsed
            .require_positional(0)
            .map_err(|error| error.to_string())?
            .to_string(),
        out: parsed.value("out").map(str::to_string),
        root: parsed.value("root").map(str::to_string),
    })
}

pub fn run(args: &Args) -> Result<(), String> {
    let entry = canonical(&args.entry)?;
    let root = match &args.root {
        Some(root) => canonical(root)?,
        None => entry
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".")),
    };
    let key = entry
        .strip_prefix(&root)
        .map_err(|_| format!("{} is not inside {}", entry.display(), root.display()))?;
    let key = key.to_string_lossy().replace('\\', "/");

    let mut bundle = Bundle::new(key.clone()).map_err(|error| error.to_string())?;
    bundle
        .add_dir("", &root)
        .map_err(|error| error.to_string())?;
    embed_import_map(&mut bundle, &root)?;
    bundle
        .add_marker(MARKER)
        .map_err(|error| error.to_string())?;
    embed_config(&mut bundle)?;
    bundle.retain_reachable();
    embed_modules(&mut bundle)?;

    let out = args
        .out
        .clone()
        .unwrap_or_else(|| Bundle::default_output(&key));
    let out = PathBuf::from(out);
    drop_output(&mut bundle, &root, &out);
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    bundle
        .append_to(&exe, &out)
        .map_err(|error| error.to_string())?;
    println!("wrote {}", out.display());
    Ok(())
}

/// A JS subpath may be served by a differently named native module.
fn module_aliases(spec: &str) -> &'static [&'static str] {
    match spec {
        "rt:ui/gpui" => &["rt:gpui"],
        _ => &[],
    }
}

fn canonical(path: &str) -> Result<PathBuf, String> {
    fs::canonicalize(path).map_err(|error| format!("cannot read {path}: {error}"))
}

fn embed_modules(bundle: &mut Bundle) -> Result<(), String> {
    let specs = module_allowlist(bundle.sources());
    let text: String = specs.iter().map(|spec| format!("{spec}\n")).collect();
    bundle
        .add_blob(rt_core::MODULE_ALLOWLIST, text)
        .map_err(|error| error.to_string())
}

/// The app's imports name a few `rt:` modules, but each of those is a JS file in
/// the embedded runtime whose relative imports reach further modules (and their
/// plugins). Walk that graph so a compiled app records every plugin it can reach.
fn module_allowlist<'a>(sources: impl Iterator<Item = (&'a str, &'a [u8])>) -> BTreeSet<String> {
    let mut scan = Scan::default();
    for (_, bytes) in sources {
        if let Ok(text) = std::str::from_utf8(bytes) {
            for spec in modules_in(text) {
                scan.add(&spec);
            }
        }
    }
    scan.finish()
}

#[derive(Default)]
struct Scan {
    specs: BTreeSet<String>,
    pending: Vec<String>,
    seen: HashSet<String>,
}

impl Scan {
    fn add(&mut self, spec: &str) {
        if !self.specs.insert(spec.to_string()) {
            return;
        }
        if let Some(path) = rt_core::module_path(spec) {
            self.queue(path);
        }
        for alias in module_aliases(spec) {
            self.add(alias);
        }
    }

    fn queue(&mut self, path: &str) {
        if self.seen.insert(path.to_string()) {
            self.pending.push(path.to_string());
        }
    }

    fn finish(mut self) -> BTreeSet<String> {
        while let Some(path) = self.pending.pop() {
            if let Some(text) = embedded_source(&path) {
                self.scan_runtime(&path, text);
            }
        }
        self.specs
    }

    fn scan_runtime(&mut self, path: &str, text: &str) {
        for spec in imports_in(text) {
            if !spec.starts_with('.') {
                self.add(&spec);
                continue;
            }
            let target = resolve_relative(path, &spec);
            if let Some(spec) = specifier_for(&target) {
                self.add(&spec);
            }
            self.queue(&target);
        }
    }
}

fn embedded_source(path: &str) -> Option<&'static str> {
    ASSETS
        .iter()
        .find(|(key, _)| *key == path)
        .map(|(_, text)| *text)
}

fn specifier_for(path: &str) -> Option<String> {
    let rest = path.strip_prefix("js/rt/")?.strip_suffix(".js")?;
    let plain = format!("rt:{rest}");
    if rt_core::module_path(&plain) == Some(path) {
        return Some(plain);
    }
    let with_extension = format!("rt:{rest}.js");
    (rt_core::module_path(&with_extension) == Some(path)).then_some(with_extension)
}

fn resolve_relative(path: &str, spec: &str) -> String {
    let base = path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    normalize(&format!("{base}/{spec}"))
}

fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

fn imports_in(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        at = match bytes[at] {
            b'/' if bytes.get(at + 1) == Some(&b'/') => skip_line(bytes, at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => skip_block(bytes, at),
            quote @ (b'\'' | b'"' | b'`') => take_literal(bytes, at, quote, &mut found),
            _ => at + 1,
        };
    }
    found
}

fn skip_line(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .position(|byte| *byte == b'\n')
        .map(|offset| at + offset + 1)
        .unwrap_or(bytes.len())
}

fn skip_block(bytes: &[u8], at: usize) -> usize {
    bytes[at + 2..]
        .windows(2)
        .position(|window| window == b"*/")
        .map(|offset| at + 2 + offset + 2)
        .unwrap_or(bytes.len())
}

fn take_literal(bytes: &[u8], at: usize, quote: u8, found: &mut Vec<String>) -> usize {
    let end = bytes[at + 1..]
        .iter()
        .position(|byte| *byte == quote)
        .map(|offset| at + 1 + offset)
        .unwrap_or(bytes.len());
    if let Ok(text) = std::str::from_utf8(&bytes[at + 1..end]) {
        let specifier =
            text.starts_with("rt:") || text.starts_with("./") || text.starts_with("../");
        if specifier && follows_keyword(bytes, at) {
            found.push(text.to_string());
        }
    }
    end + 1
}

/// Only import/export targets count: a `Symbol('rt:x')` description or an error
/// template is not a dependency.
fn follows_keyword(bytes: &[u8], at: usize) -> bool {
    let mut start = at;
    while start > 0 && bytes[start - 1].is_ascii_whitespace() {
        start -= 1;
    }
    if start > 0 && bytes[start - 1] == b'(' {
        let mut before = start - 1;
        while before > 0 && bytes[before - 1].is_ascii_whitespace() {
            before -= 1;
        }
        return ends_with_keyword(bytes, before, b"import");
    }
    ends_with_keyword(bytes, start, b"from") || ends_with_keyword(bytes, start, b"import")
}

fn ends_with_keyword(bytes: &[u8], end: usize, keyword: &[u8]) -> bool {
    let Some(start) = end.checked_sub(keyword.len()) else {
        return false;
    };
    &bytes[start..end] == keyword && (start == 0 || !is_identifier_byte(bytes[start - 1]))
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$')
}

fn modules_in(text: &str) -> Vec<String> {
    let mut specs = Vec::new();
    for (index, _) in text.match_indices("rt:") {
        let rest = &text[index..];
        let end = rest
            .find(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.' | '/'))
            })
            .unwrap_or(rest.len());
        let spec = &rest[..end];
        if spec.len() > 3 && !specs.iter().any(|known| known == spec) {
            specs.push(spec.to_string());
        }
    }
    specs
}

/// A compiled program runs without a checkout, so it carries the
/// `.jsrex/config.json` an app reads through `rt:std`. Bundled at the path the
/// program's root resolves there, it is the same answer the app gets on disk,
/// so the binder reads host/port from the program's own configuration.
fn embed_config(bundle: &mut Bundle) -> Result<(), String> {
    let Some(path) = config_source() else {
        return Ok(());
    };
    let bytes =
        fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let target = format!("../{CONFIG_DIR}/{CONFIG_FILE}");
    bundle
        .add_blob(&target, bytes)
        .map_err(|error| error.to_string())
}

fn config_source() -> Option<PathBuf> {
    std::env::var_os("JSREX_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(|dir| PathBuf::from(dir).join("jsrex")))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/jsrex")))
        .map(|dir| dir.join(CONFIG_FILE))
        .filter(|file| file.is_file())
}

fn embed_import_map(bundle: &mut Bundle, root: &Path) -> Result<(), String> {
    let Some(path) = crate::nearest_import_map(Some(root)) else {
        return Ok(());
    };
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    bundle.add_import_map(text);
    Ok(())
}

fn drop_output(bundle: &mut Bundle, root: &Path, out: &Path) {
    let absolute = if out.is_absolute() {
        out.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(out)
    };
    let Ok(relative) = absolute.strip_prefix(root) else {
        return;
    };
    bundle.remove(&relative.to_string_lossy().replace('\\', "/"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::parse::parse as parse_args;

    fn parsed(list: &[&str]) -> Result<Args, String> {
        let argv: Vec<String> = list.iter().map(|value| (*value).to_string()).collect();
        from_parsed(parse_args(&argv).map_err(|error| error.to_string())?)
    }

    #[test]
    fn parses_entry_and_output() {
        let args =
            parsed(&["compile", "app.js", "--out", "app", "--root", "site"]).expect("parses");
        assert_eq!(args.entry, "app.js");
        assert_eq!(args.out.as_deref(), Some("app"));
        assert_eq!(args.root.as_deref(), Some("site"));
    }

    #[test]
    fn requires_an_entry() {
        assert!(parsed(&["compile"]).is_err());
        assert!(parsed(&["compile", "app.js", "extra"]).is_err());
    }

    #[test]
    fn finds_module_specifiers_in_source() {
        let text = "import { gpu } from 'rt:gpu'\nimport 'rt:http/server'\nconst x = 'rt:gpu'";
        assert_eq!(modules_in(text), vec!["rt:gpu", "rt:http/server"]);
    }

    fn allowlist_of(source: &str) -> String {
        let mut bundle = Bundle::new("app.js").expect("bundle");
        bundle.add_blob("app.js", source).expect("blob");
        embed_modules(&mut bundle).expect("allowlist");
        let mut found = String::new();
        for (path, bytes) in bundle.sources() {
            if path == rt_core::MODULE_ALLOWLIST {
                found = std::str::from_utf8(bytes).expect("utf8").to_string();
            }
        }
        found
    }

    #[test]
    fn a_bundle_records_the_allowlist() {
        let text = allowlist_of("import 'rt:gpu'\nimport 'rt:std'");
        assert!(text.lines().any(|line| line == "rt:gpu"), "{text}");
        assert!(text.lines().any(|line| line == "rt:std"), "{text}");
    }

    #[test]
    fn std_records_the_ffi_plugin_it_re_exports() {
        let text = allowlist_of("import { dlopen } from 'rt:std'");
        assert!(text.lines().any(|line| line == "rt:ffi"), "{text}");
    }

    #[test]
    fn a_ui_subpath_records_the_native_module_it_needs() {
        let text = allowlist_of("import { Window } from 'rt:ui/gpui'");
        assert!(text.lines().any(|line| line == "rt:gpui"), "{text}");
        let text = allowlist_of("import { Window } from 'rt:ui/webview'");
        assert!(text.lines().any(|line| line == "rt:ui/webview"), "{text}");
    }

    #[test]
    fn relative_and_comment_specifiers_are_told_apart() {
        let text = "// import 'rt:fake'\nexport * from './ffi.js'";
        assert_eq!(imports_in(text), vec!["./ffi.js"]);
    }

    #[test]
    fn ignores_plain_text_without_a_specifier() {
        assert!(modules_in("the rt: prefix alone").is_empty());
        assert_eq!(modules_in("rt:audio.js"), vec!["rt:audio.js"]);
    }
}
