//! The source graph a test can reach.
//!
//! Every worker loads native modules *before* the entry evaluates, so which
//! modules a file needs has to be decided from source alone. This walks import
//! literals from the test file through the same resolver the runtime uses, and
//! concatenates the reached sources so a caller can look for op prefixes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rt_core::loader::{file_url_to_path, path_to_file_url};
use rt_core::{resolve_specifier, ImportMap};

pub(crate) struct Reach {
    pub(crate) sources: String,
    pub(crate) unknown: bool,
}

pub(crate) struct Graph<'a> {
    root: &'a Path,
    import_map: &'a ImportMap,
    texts: RefCell<HashMap<PathBuf, Option<Rc<String>>>>,
}

impl<'a> Graph<'a> {
    pub(crate) fn new(root: &'a Path, import_map: &'a ImportMap) -> Self {
        Self {
            root,
            import_map,
            texts: RefCell::new(HashMap::new()),
        }
    }

    pub(crate) fn reach(&self, entry: &Path) -> Reach {
        let mut pending = vec![entry.to_path_buf()];
        let mut seen = HashSet::new();
        let mut reach = Reach {
            sources: String::new(),
            unknown: false,
        };
        while let Some(file) = pending.pop() {
            if !seen.insert(file.clone()) {
                continue;
            }
            let Some(text) = self.text(&file) else {
                reach.unknown = true;
                continue;
            };
            for specifier in scan(&text) {
                if self.resolve(&file, &specifier, &mut pending).is_err() {
                    reach.unknown = true;
                }
            }
            reach.sources.push_str(&text);
            reach.sources.push('\n');
        }
        reach
    }

    fn text(&self, file: &Path) -> Option<Rc<String>> {
        if let Some(text) = self.texts.borrow().get(file) {
            return text.clone();
        }
        let text = std::fs::read_to_string(file).ok().map(Rc::new);
        self.texts
            .borrow_mut()
            .insert(file.to_path_buf(), text.clone());
        text
    }

    fn resolve(&self, file: &Path, specifier: &str, pending: &mut Vec<PathBuf>) -> Result<(), ()> {
        let referrer = path_to_file_url(file);
        let Ok(url) = resolve_specifier(self.root, self.import_map, specifier, &referrer) else {
            return Ok(());
        };
        if let Some(path) = file_url_to_path(&url) {
            if path.is_file() {
                pending.push(path);
            }
            return Ok(());
        }
        match url.starts_with("node:") {
            true => Ok(()),
            false => Err(()),
        }
    }
}

/// Every module specifier a source names statically (`import`, `export … from`,
/// and `import('…')`). Computed imports are skipped: a worker's native modules
/// are fixed before evaluation, so a specifier built at runtime has no bearing.
fn scan(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < source.len() {
        at = step(source, at, &mut found);
    }
    found
}

fn step(source: &str, at: usize, found: &mut Vec<String>) -> usize {
    let bytes = source.as_bytes();
    match bytes[at] {
        b'/' if bytes.get(at + 1) == Some(&b'/') => line_end(bytes, at),
        b'/' if bytes.get(at + 1) == Some(&b'*') => block_end(bytes, at),
        b'\'' | b'"' => skip_string(bytes, at),
        b'`' => skip_template(bytes, at),
        byte if is_ident(byte) => identifier(source, at, found),
        _ => at + 1,
    }
}

fn identifier(source: &str, at: usize, found: &mut Vec<String>) -> usize {
    let end = token_end(source.as_bytes(), at);
    let name = &source[at..end];
    if name != "import" && name != "from" {
        return end;
    }
    let bytes = source.as_bytes();
    let after = skip_space(bytes, end);
    match bytes.get(after) {
        Some(b'\'') | Some(b'"') => push_literal(source, after, found),
        Some(b'(') if name == "import" => {
            let inner = skip_space(bytes, after + 1);
            match bytes.get(inner) {
                Some(b'\'') | Some(b'"') => push_literal(source, inner, found),
                _ => end,
            }
        }
        _ => end,
    }
}

fn push_literal(source: &str, at: usize, found: &mut Vec<String>) -> usize {
    let next = skip_string(source.as_bytes(), at);
    let body = source
        .get(at + 1..next.saturating_sub(1))
        .unwrap_or_default();
    found.push(body.to_string());
    next
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn token_end(bytes: &[u8], at: usize) -> usize {
    let mut index = at;
    while index < bytes.len() && is_ident(bytes[index]) {
        index += 1;
    }
    index
}

fn skip_space(bytes: &[u8], at: usize) -> usize {
    let mut index = at;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn skip_string(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut index = at + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

fn skip_template(bytes: &[u8], at: usize) -> usize {
    let mut index = at + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'`' => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

fn line_end(bytes: &[u8], at: usize) -> usize {
    match bytes[at..].iter().position(|byte| *byte == b'\n') {
        Some(offset) => at + offset + 1,
        None => bytes.len(),
    }
}

fn block_end(bytes: &[u8], at: usize) -> usize {
    match bytes[at + 2..].windows(2).position(|pair| pair == b"*/") {
        Some(offset) => at + 2 + offset + 2,
        None => bytes.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_static_specifiers_only() {
        assert_eq!(
            scan("import a from './a.js'\nexport * from 'rt:bus'\nimport './b.js'\n"),
            vec!["./a.js", "rt:bus", "./b.js"]
        );
        assert_eq!(
            scan("const x = await import('./late.js')"),
            vec!["./late.js"]
        );
        assert!(scan("const x = await import(name)").is_empty());
        assert!(scan("const from = tidy(value)").is_empty());
    }

    #[test]
    fn ignores_comments_and_strings() {
        let source = "// import x from './no.js'\n/* import y from './no.js' */\nconst s = \"import z from './no.js'\"\n";
        assert!(scan(source).is_empty());
    }
}
