//! Config-file readers: project, node inventory, token metadata and paths.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{CLOUD_ROOT, DEPLOY_ROOT};

const PROJECT: &str = ".jsrex.json";
const SECRET_KEYS: &[&str] = &[
    "token",
    "token_file",
    "tokenFile",
    "ssh",
    "signing_key",
    "url",
];

pub(super) struct Project {
    pub(super) file: PathBuf,
    pub(super) node: Option<String>,
    pub(super) app: Option<String>,
    pub(super) host: Option<String>,
    pub(super) dir: Option<PathBuf>,
    pub(super) entry: Option<String>,
    pub(super) projects: Option<String>,
}

impl Project {
    pub(super) fn parse(base: &Path, file: &Path, value: &Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err(format!("{} must contain an object", file.display()));
        };
        for key in SECRET_KEYS {
            if object.contains_key(*key) {
                return Err(format!("{} must not contain {key}", file.display()));
            }
        }
        let dir = text_of(value, "dir").map(|value| base.join(value));
        Ok(Self {
            file: file.to_path_buf(),
            node: text_of(value, "node"),
            app: text_of(value, "app"),
            host: text_of(value, "host"),
            dir,
            entry: text_of(value, "entry"),
            projects: text_of(value, "projects"),
        })
    }
}

pub(super) fn find_project(cwd: &Path) -> Result<Option<Project>, String> {
    let mut dir = cwd.to_path_buf();
    loop {
        let file = dir.join(PROJECT);
        if file.is_file() {
            let text = fs::read_to_string(&file)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            return Ok(Some(Project::parse(&dir, &file, &value)?));
        }
        if !dir.pop() {
            return Ok(None);
        }
    }
}

pub(super) fn config_dir() -> PathBuf {
    rt_paths::config_dir()
}

pub(super) fn state_dir() -> PathBuf {
    rt_paths::state_dir()
}

pub(super) fn read_json(path: &Path) -> Result<Option<Value>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn find_node<'a>(
    nodes: &'a BTreeMap<String, Value>,
    name: &str,
) -> Option<(&'a str, &'a Value)> {
    if let Some((key, value)) = nodes.get_key_value(name) {
        return Some((key.as_str(), value));
    }
    nodes.iter().find_map(|(key, value)| {
        let aliases = value.get("aliases").and_then(Value::as_array)?;
        aliases
            .iter()
            .any(|alias| alias.as_str() == Some(name))
            .then_some((key.as_str(), value))
    })
}

pub(super) fn unknown_node(name: &str, nodes: &BTreeMap<String, Value>) -> String {
    let known: Vec<&str> = nodes.keys().map(String::as_str).collect();
    if known.is_empty() {
        format!("unknown node `{name}`; add one with `jsrex node add`")
    } else {
        format!("unknown node `{name}` (configured: {})", known.join(", "))
    }
}

pub(super) fn roots(
    record: Option<&Value>,
    override_root: Option<&str>,
    cloud: bool,
) -> (String, String) {
    let deploy = text_of_opt(record, "deploy_root").unwrap_or_else(|| DEPLOY_ROOT.to_string());
    let cloud_root = text_of_opt(record, "cloud_root").unwrap_or_else(|| CLOUD_ROOT.to_string());
    match override_root {
        Some(root) if cloud => (deploy, trim(root)),
        Some(root) => (trim(root), cloud_root),
        None => (deploy, cloud_root),
    }
}

pub(super) fn token_of(record: &Value) -> super::Token {
    super::Token {
        file: text_of(record, "file"),
        secret: text_of(record, "secret"),
        scope: record
            .get("scope")
            .and_then(Value::as_array)
            .map(|scope| {
                scope
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        exp: record.get("exp").and_then(Value::as_i64),
    }
}

pub(super) fn text_of(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

pub(super) fn trim(value: &str) -> String {
    value.trim_end_matches('/').to_string()
}

fn text_of_opt(value: Option<&Value>, key: &str) -> Option<String> {
    value.and_then(|value| text_of(value, key))
}
