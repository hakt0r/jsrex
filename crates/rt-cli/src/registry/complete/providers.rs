//! Completion providers. Every provider is local-only and never fails loudly.

use std::fs;
use std::path::PathBuf;

use super::{matches, Candidate};
use crate::registry::types::Complete;

const KINDS: &[&str] = &["app", "zone", "cert", "gateway", "node"];
const SCOPES: &[&str] = &["deploy", "cloud", "ops", "read", "dns", "certs"];
const PRESETS: &[&str] = &["deploy", "cloud", "ops", "read", "dns", "certs"];
const PROVIDERS: &[&str] = &[
    "systemd/system",
    "systemd/user",
    "desktop",
    "file",
    "plaintext",
];

pub(super) fn provider(complete: Complete, prefix: &str) -> Vec<Candidate> {
    let mut items = match complete {
        Complete::None => Vec::new(),
        Complete::Static(values) => fixed(values, prefix, "value"),
        Complete::Files => path_candidates(prefix, false),
        Complete::Dirs => path_candidates(prefix, true),
        Complete::Nodes => keys_from(config_file("nodes.json"), "nodes")
            .into_iter()
            .filter(|value| matches(value, prefix))
            .map(|value| candidate(&value, "node", ""))
            .collect(),
        Complete::Apps => apps()
            .into_iter()
            .filter(|item| matches(&item.value, prefix))
            .collect(),
        Complete::Secrets => keys_from(state_file("secrets.json"), "keys")
            .into_iter()
            .filter(|value| matches(value, prefix))
            .map(|value| candidate(&value, "secret", ""))
            .collect(),
        Complete::Hosts => Vec::new(),
        Complete::Kinds => fixed(KINDS, prefix, "kind"),
        Complete::Scopes => fixed(SCOPES, prefix, "scope"),
        Complete::Presets => fixed(PRESETS, prefix, "preset"),
        Complete::Providers => fixed(PROVIDERS, prefix, "provider"),
        Complete::Tasks => crate::task::names()
            .unwrap_or_default()
            .into_iter()
            .filter(|value| matches(value, prefix))
            .map(|value| candidate(&value, "task", ""))
            .collect(),
    };
    items.sort_by(|left, right| left.value.cmp(&right.value));
    items
}

fn fixed(values: &[&str], prefix: &str, kind: &'static str) -> Vec<Candidate> {
    values
        .iter()
        .filter(|value| matches(value, prefix))
        .map(|value| candidate(value, kind, ""))
        .collect()
}

pub(super) fn candidate(value: &str, kind: &'static str, description: &str) -> Candidate {
    Candidate {
        value: value.to_string(),
        kind,
        description: description.to_string(),
    }
}

fn path_candidates(prefix: &str, dirs_only: bool) -> Vec<Candidate> {
    let (parent, base) = match prefix.rfind('/') {
        Some(index) => (&prefix[..=index], &prefix[index + 1..]),
        None => ("", prefix),
    };
    let dir = if parent.is_empty() { "." } else { parent };
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(base) {
            continue;
        }
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        if dirs_only && !is_dir {
            continue;
        }
        let mut value = format!("{parent}{name}");
        if is_dir {
            value.push('/');
        }
        items.push(Candidate {
            value,
            kind: if is_dir { "dir" } else { "file" },
            description: String::new(),
        });
    }
    items
}

fn apps() -> Vec<Candidate> {
    let Some((dir, text)) = project_text() else {
        return Vec::new();
    };
    let mut items = Vec::new();
    if let Some(app) = string_value(&text, "app") {
        items.push(candidate(&app, "app", ""));
    }
    if let Some(projects) = string_value(&text, "projects") {
        if let Ok(read) = fs::read_dir(dir.join(projects)) {
            for entry in read.flatten() {
                if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                    items.push(candidate(&entry.file_name().to_string_lossy(), "app", ""));
                }
            }
        }
    }
    items
}

fn project_text() -> Option<(PathBuf, String)> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        let file = dir.join(".jsrex.json");
        if let Ok(text) = fs::read_to_string(&file) {
            return Some((dir, text));
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn config_file(name: &str) -> PathBuf {
    config_dir().join(name)
}

fn state_file(name: &str) -> PathBuf {
    state_dir().join(name)
}

fn config_dir() -> PathBuf {
    rt_paths::config_dir()
}

fn state_dir() -> PathBuf {
    rt_paths::state_dir()
}

fn keys_from(path: PathBuf, section: &str) -> Vec<String> {
    fs::read_to_string(path)
        .map(|text| keys_under(&text, section))
        .unwrap_or_default()
}

fn keys_under(text: &str, section: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let Some(start) = section_start(bytes, section) else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    let mut depth = 0usize;
    let mut index = start;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let Some((value, next)) = read_string(bytes, index) else {
                    break;
                };
                let after = skip_ws(bytes, next);
                if depth == 0 && after < bytes.len() && bytes[after] == b':' {
                    keys.push(value);
                }
                index = next;
            }
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    keys
}

fn section_start(bytes: &[u8], section: &str) -> Option<usize> {
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'"' {
            let (name, next) = read_string(bytes, index)?;
            let after = skip_ws(bytes, next);
            if after < bytes.len() && bytes[after] == b':' {
                let value = skip_ws(bytes, after + 1);
                if name == section && value < bytes.len() && bytes[value] == b'{' {
                    return Some(value + 1);
                }
            }
            index = next;
        } else {
            index += 1;
        }
    }
    None
}

fn string_value(text: &str, key: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'"' {
            let (name, next) = read_string(bytes, index)?;
            let after = skip_ws(bytes, next);
            if after < bytes.len() && bytes[after] == b':' {
                let value = skip_ws(bytes, after + 1);
                if name == key && value < bytes.len() && bytes[value] == b'"' {
                    return read_string(bytes, value).map(|(value, _)| value);
                }
            }
            index = next;
        } else {
            index += 1;
        }
    }
    None
}

fn read_string(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = Vec::new();
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => {
                index += 1;
                if let Some(value) = bytes.get(index) {
                    out.push(*value);
                }
                index += 1;
            }
            b'"' => {
                return Some((String::from_utf8_lossy(&out).into_owned(), index + 1));
            }
            value => {
                out.push(value);
                index += 1;
            }
        }
    }
    None
}

fn skip_ws(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}
