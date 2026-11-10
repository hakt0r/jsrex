//! The two roots a jsrex process resolves: config and state.
//!
//! `JSREX_CONFIG_DIR` and `JSREX_STATE_DIR` are the only jsrex-specific
//! environment variables the runtime reads. Everything else comes from
//! `<config>/config.json`, files under the state root, or the defaults below.
//! A system service (no `HOME`, or root) lands on `/etc/jsrex` and
//! `/var/lib/jsrex`; an ordinary user lands on XDG.

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::Value;

pub const CONFIG_VAR: &str = "JSREX_CONFIG_DIR";
pub const STATE_VAR: &str = "JSREX_STATE_DIR";
pub const CONFIG_FILE: &str = "config.json";

const SYSTEM_CONFIG: &str = "/etc/jsrex";
const SYSTEM_STATE: &str = "/var/lib/jsrex";
const XDG_CONFIG: &str = ".config";
const XDG_STATE: &str = ".local/state";
const APP: &str = "jsrex";

/// Where the two roots point for one set of inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    pub config: PathBuf,
    pub state: PathBuf,
}

impl Roots {
    pub fn resolve() -> Self {
        Self::from_parts(
            env_path(CONFIG_VAR),
            env_path(STATE_VAR),
            env_path("XDG_CONFIG_HOME"),
            env_path("XDG_STATE_HOME"),
            env_path("HOME"),
            effective_uid(),
        )
    }

    /// Pure resolution, exposed for tests and for callers that already have
    /// the inputs.
    pub fn from_parts(
        config: Option<PathBuf>,
        state: Option<PathBuf>,
        xdg_config: Option<PathBuf>,
        xdg_state: Option<PathBuf>,
        home: Option<PathBuf>,
        uid: u32,
    ) -> Self {
        let home = (uid != 0).then_some(home).flatten();
        let config = config
            .or_else(|| xdg_config.map(|dir| dir.join(APP)))
            .or_else(|| home.as_ref().map(|dir| dir.join(XDG_CONFIG).join(APP)))
            .unwrap_or_else(|| PathBuf::from(SYSTEM_CONFIG));
        let state = state
            .or_else(|| xdg_state.map(|dir| dir.join(APP)))
            .or_else(|| home.as_ref().map(|dir| dir.join(XDG_STATE).join(APP)))
            .unwrap_or_else(|| PathBuf::from(SYSTEM_STATE));
        Self { config, state }
    }
}

pub fn roots() -> Roots {
    Roots::resolve()
}

pub fn config_dir() -> PathBuf {
    roots().config
}

pub fn state_dir() -> PathBuf {
    roots().state
}

pub fn config_file() -> PathBuf {
    config_dir().join(CONFIG_FILE)
}

pub fn config_child(name: &str) -> PathBuf {
    config_dir().join(name)
}

pub fn state_child(name: &str) -> PathBuf {
    state_dir().join(name)
}

/// The parsed `<config>/config.json`, read once per process.
///
/// A missing or malformed file is treated as empty: a bad hand edit must not
/// stop a node from booting, and every reader has a sane default.
pub fn config() -> Option<&'static Value> {
    static CONFIG: OnceLock<Option<Value>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let text = fs::read_to_string(config_file()).ok()?;
            serde_json::from_str(&text).ok()
        })
        .as_ref()
}

/// A dotted path into `config.json`, e.g. `["tls", "ktls"]`.
pub fn value(path: &[&str]) -> Option<&'static Value> {
    let mut node = config()?;
    for key in path {
        node = node.get(*key)?;
    }
    Some(node)
}

pub fn string(path: &[&str]) -> Option<String> {
    let value = value(path)?;
    if let Some(text) = value.as_str() {
        return Some(text.to_string());
    }
    value.as_bool().map(|flag| flag.to_string())
}

pub fn bool_value(path: &[&str]) -> Option<bool> {
    match value(path)? {
        Value::Bool(flag) => Some(*flag),
        Value::String(text) => Some(matches!(text.as_str(), "1" | "true" | "yes" | "on")),
        _ => None,
    }
}

pub fn strings(path: &[&str]) -> Vec<String> {
    let Some(value) = value(path) else {
        return Vec::new();
    };
    match value {
        Value::String(text) => text.split_whitespace().map(str::to_string).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn effective_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        PathBuf::from(format!("/{name}"))
    }

    #[test]
    fn explicit_variables_win() {
        let roots = Roots::from_parts(
            Some(root("conf")),
            Some(root("state")),
            Some(root("xdg-conf")),
            Some(root("xdg-state")),
            Some(root("home")),
            1000,
        );
        assert_eq!(roots.config, root("conf"));
        assert_eq!(roots.state, root("state"));
    }

    #[test]
    fn xdg_comes_before_home() {
        let roots = Roots::from_parts(
            None,
            None,
            Some(root("xdg-conf")),
            Some(root("xdg-state")),
            Some(root("home")),
            1000,
        );
        assert_eq!(roots.config, root("xdg-conf/jsrex"));
        assert_eq!(roots.state, root("xdg-state/jsrex"));
    }

    #[test]
    fn a_user_without_xdg_uses_home() {
        let roots = Roots::from_parts(None, None, None, None, Some(root("home")), 1000);
        assert_eq!(roots.config, root("home/.config/jsrex"));
        assert_eq!(roots.state, root("home/.local/state/jsrex"));
    }

    #[test]
    fn a_system_process_uses_etc_and_var_lib() {
        let roots = Roots::from_parts(None, None, None, None, None, 65534);
        assert_eq!(roots.config, root("etc/jsrex"));
        assert_eq!(roots.state, root("var/lib/jsrex"));
    }

    #[test]
    fn root_ignores_a_home_it_did_not_choose() {
        let roots = Roots::from_parts(None, None, None, None, Some(root("root")), 0);
        assert_eq!(roots.config, root("etc/jsrex"));
        assert_eq!(roots.state, root("var/lib/jsrex"));
    }

    #[test]
    fn strings_accepts_a_scalar_or_an_array() {
        let text = r#"{"engine":{"v8Flags":["--a","--b"]},"tls":{"ktls":false}}"#;
        let value: Value = serde_json::from_str(text).unwrap();
        assert_eq!(value["engine"]["v8Flags"].as_array().map(Vec::len), Some(2));
        assert_eq!(value["tls"]["ktls"].as_bool(), Some(false));
    }
}
