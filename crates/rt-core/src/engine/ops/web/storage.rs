//! `localStorage` / `sessionStorage` backing. jsrex has no origins or
//! `location`, so there is one store per process (see the placement note in
//! `ops/web/mod.rs`). The ops are plain synchronous file IO: the spec API is
//! synchronous, so a blocking whole-file write is acceptable and keeps the
//! native side tiny.

use std::io;
use std::path::PathBuf;

use deno_core::op2;

/// The bound the JS surface enforces too (`js/rt/web/storage.js`): a few MiB of
/// serialized data, matching the de-facto 5 MiB per-origin `localStorage` budget
/// browsers ship (the WHATWG Storage Standard leaves the number to the UA).
/// Repeated here as a backstop so a caller that bypasses the JS layer cannot
/// write an unbounded store; the JS layer maps the failure to the spec's
/// `QuotaExceededError`.
const MAX_STORAGE_BYTES: usize = 5 * 1024 * 1024;

/// The JSON object text for `scope`'s store, or `"{}"` when there is none.
/// `session` is memory-only and never touches disk.
#[op2]
#[string]
pub(crate) fn op_web_storage_load(#[string] scope: String) -> Result<String, io::Error> {
    load_scope(&scope)
}

/// Write `json` as `scope`'s store. A no-op for `session`.
#[op2(fast)]
pub(crate) fn op_web_storage_save(
    #[string] scope: String,
    #[string] json: String,
) -> Result<(), io::Error> {
    save_scope(&scope, &json)
}

fn load_scope(scope: &str) -> Result<String, io::Error> {
    let Some(file) = storage_file(scope)? else {
        return Ok("{}".to_string());
    };
    match std::fs::read_to_string(&file) {
        Ok(text) if !text.trim().is_empty() => Ok(text),
        Ok(_) => Ok("{}".to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok("{}".to_string()),
        Err(error) => Err(error),
    }
}

fn save_scope(scope: &str, json: &str) -> Result<(), io::Error> {
    let Some(file) = storage_file(scope)? else {
        return Ok(());
    };
    if json.len() > MAX_STORAGE_BYTES {
        return Err(io::Error::other(format!(
            "storage quota of {MAX_STORAGE_BYTES} bytes exceeded"
        )));
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&file, json)
}

/// `local` maps to `storage.json` under the storage dir; every other scope
/// (`session`) has no file.
fn storage_file(scope: &str) -> Result<Option<PathBuf>, io::Error> {
    if scope != "local" {
        return Ok(None);
    }
    Ok(Some(storage_dir()?.join("storage.json")))
}

/// `config.json` `storage`, else `<state>/storage`. The state root is resolved
/// once by `rt-paths`; there is no separate storage environment variable.
fn storage_dir() -> Result<PathBuf, io::Error> {
    if let Some(dir) = rt_paths::string(&["storage"]) {
        return Ok(PathBuf::from(dir));
    }
    Ok(rt_paths::state_child("storage"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV: Mutex<()> = Mutex::new(());

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("jsrex-storage-unit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn resolves_scope_to_paths() {
        let _guard = ENV.lock().expect("env lock");
        let dir = temp_dir("path");
        std::env::set_var("JSREX_STATE_DIR", &dir);
        assert_eq!(storage_dir().expect("dir"), dir.join("storage"));
        assert_eq!(
            storage_file("local").expect("local"),
            Some(dir.join("storage/storage.json"))
        );
        assert_eq!(storage_file("session").expect("session"), None);
        std::env::remove_var("JSREX_STATE_DIR");
    }

    #[test]
    fn save_then_load_round_trips() {
        let _guard = ENV.lock().expect("env lock");
        let dir = temp_dir("roundtrip");
        std::env::set_var("JSREX_STATE_DIR", &dir);
        save_scope("local", r#"{"a":"1","b":"two"}"#).expect("save");
        assert_eq!(load_scope("local").expect("load"), r#"{"a":"1","b":"two"}"#);
        std::env::remove_var("JSREX_STATE_DIR");
    }

    #[test]
    fn an_oversized_store_is_refused() {
        let _guard = ENV.lock().expect("env lock");
        let dir = temp_dir("quota");
        std::env::set_var("JSREX_STATE_DIR", &dir);
        let huge = format!("{{\"k\":\"{}\"}}", "x".repeat(MAX_STORAGE_BYTES));
        let error = save_scope("local", &huge).expect_err("over quota");
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(!dir.join("storage/storage.json").exists());
        std::env::remove_var("JSREX_STATE_DIR");
    }

    #[test]
    fn missing_and_session_loads_are_empty() {
        let _guard = ENV.lock().expect("env lock");
        let dir = temp_dir("empty");
        std::env::set_var("JSREX_STATE_DIR", &dir);
        assert_eq!(load_scope("local").expect("load"), "{}");
        assert_eq!(load_scope("session").expect("load"), "{}");
        save_scope("session", r#"{"x":"y"}"#).expect("save");
        assert!(!dir.join("storage/storage.json").exists());
        std::env::remove_var("JSREX_STATE_DIR");
    }
}
