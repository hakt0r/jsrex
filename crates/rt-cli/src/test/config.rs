//! Per-directory test configuration: `jsrex.test.json`.
//!
//! A suite that needs an environment variable can only get it from the parent —
//! the worker's module graph is linked before any test code runs. The nearest
//! `jsrex.test.json` above the test file, up to the directory `jsrex test` was
//! invoked from, supplies those variables:
//!
//! ```json
//! { "env": { "AUTH_MEMORY": "1" } }
//! ```
//!
//! Only `env` exists for now: a key nobody reads is a typo, so anything else is
//! rejected instead of silently ignored.

use std::path::{Path, PathBuf};

const NAME: &str = "jsrex.test.json";
const KEYS: [&str; 1] = ["env"];

#[derive(Default)]
pub(crate) struct TestConfig {
    pub(crate) env: Vec<(String, String)>,
}

pub(crate) fn load(file: &Path) -> Result<TestConfig, String> {
    let Ok(root) = std::env::current_dir() else {
        return Ok(TestConfig::default());
    };
    load_within(file, Some(&root))
}

fn load_within(file: &Path, root: Option<&Path>) -> Result<TestConfig, String> {
    let Some(path) = nearest(file, root) else {
        return Ok(TestConfig::default());
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse(&text).map_err(|error| format!("cannot parse {}: {error}", path.display()))
}

fn nearest(file: &Path, root: Option<&Path>) -> Option<PathBuf> {
    for dir in file.parent()?.ancestors() {
        let candidate = dir.join(NAME);
        if candidate.is_file() {
            return Some(candidate);
        }
        if root == Some(dir) {
            break;
        }
    }
    None
}

fn parse(text: &str) -> Result<TestConfig, String> {
    let document: serde_json::Value =
        serde_json::from_str(text).map_err(|error| error.to_string())?;
    let known = document
        .as_object()
        .ok_or_else(|| "the document must be an object".to_string())?;
    for key in known.keys() {
        if !KEYS.contains(&key.as_str()) {
            return Err(format!(
                "unknown key `{key}` (expected {})",
                KEYS.join(", ")
            ));
        }
    }
    let Some(env) = document.get("env") else {
        return Ok(TestConfig::default());
    };
    let values = env
        .as_object()
        .ok_or_else(|| "`env` must be an object".to_string())?;
    let mut config = TestConfig::default();
    for (name, value) in values {
        let value = value
            .as_str()
            .ok_or_else(|| format!("`env.{name}` must be a string"))?;
        config.env.push((name.clone(), value.to_string()));
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jsrex-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        dir
    }

    #[test]
    fn reads_env_from_the_nearest_config() {
        let dir = scratch("nearest");
        std::fs::write(dir.join(NAME), r#"{"env":{"AUTH_MEMORY":"1"}}"#).unwrap();
        let file = dir.join("nested/a.test.js");
        std::fs::write(&file, "").unwrap();

        let config = load_within(&file, Some(&dir)).unwrap();
        assert_eq!(
            config.env,
            vec![("AUTH_MEMORY".to_string(), "1".to_string())]
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_file_is_no_configuration() {
        let dir = scratch("missing");
        let file = dir.join("nested/a.test.js");
        std::fs::write(&file, "").unwrap();

        assert!(load_within(&file, Some(&dir)).unwrap().env.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stops_at_the_invocation_root() {
        let dir = scratch("root");
        std::fs::write(dir.join(NAME), r#"{"env":{"OUTER":"1"}}"#).unwrap();
        let inner = dir.join("nested");
        let file = inner.join("a.test.js");
        std::fs::write(&file, "").unwrap();

        assert!(load_within(&file, Some(&inner)).unwrap().env.is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_unknown_keys_and_non_string_values() {
        assert!(parse(r#"{"envs":{}}"#).is_err());
        assert!(parse(r#"{"env":{"A":1}}"#).is_err());
        assert!(parse("[]").is_err());
        assert!(parse(r#"{"env":{}}"#).unwrap().env.is_empty());
    }
}
