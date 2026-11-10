use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

pub const SECRETS_FILE: &str = "secrets.json";
pub const MASTERKEY_FILE: &str = "masterkey";
const PRIVATE_MASK: u32 = 0o077;
const PRIVATE_MODE: u32 = 0o600;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Store {
    #[serde(default = "version_one")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masterkey: Option<String>,
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: version_one(),
            scope: None,
            masterkey: None,
            keys: BTreeMap::new(),
        }
    }
}

fn version_one() -> u32 {
    1
}

/// The jsrex state directory — the same root `tokens.json` and cells use.
///
/// Resolution lives in `rt-paths`: `JSREX_STATE_DIR` or the XDG/system default.
/// There is deliberately no other secrets environment variable.
pub fn state_dir() -> Result<PathBuf> {
    Ok(rt_paths::state_dir())
}

pub fn secrets_file(dir: &Path) -> PathBuf {
    dir.join(SECRETS_FILE)
}

pub fn masterkey_file(dir: &Path) -> PathBuf {
    dir.join(MASTERKEY_FILE)
}

pub fn read(dir: &Path) -> Result<Store> {
    let file = secrets_file(dir);
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Store::default()),
        Err(error) => return Err(Error::Io(error)),
    };
    check_private(&file)?;
    serde_json::from_slice(&bytes).map_err(Error::Json)
}

pub fn write(dir: &Path, store: &Store) -> Result<()> {
    let file = secrets_file(dir);
    let bytes = serde_json::to_vec_pretty(store)?;
    write_private(dir, &file, &bytes)
}

pub fn read_masterkey(dir: &Path) -> Result<Option<String>> {
    let file = masterkey_file(dir);
    match fs::read_to_string(&file) {
        Ok(text) => {
            check_private(&file)?;
            Ok(Some(text.trim().to_string()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Io(error)),
    }
}

pub fn write_masterkey(dir: &Path, value: &str) -> Result<()> {
    let file = masterkey_file(dir);
    write_private(dir, &file, value.as_bytes())
}

pub fn remove_masterkey(dir: &Path) -> Result<()> {
    match fs::remove_file(masterkey_file(dir)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Error::Io(error)),
    }
}

fn write_private(dir: &Path, file: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(dir)?;
    let temp = temp_path(file);
    {
        let mut handle = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(PRIVATE_MODE)
            .open(&temp)?;
        handle.write_all(bytes)?;
        handle.sync_all()?;
    }
    fs::set_permissions(&temp, fs::Permissions::from_mode(PRIVATE_MODE))?;
    fs::rename(&temp, file)?;
    Ok(())
}

fn temp_path(file: &Path) -> PathBuf {
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("secrets");
    file.with_file_name(format!(".{name}.tmp"))
}

fn check_private(file: &Path) -> Result<()> {
    let mode = fs::metadata(file)?.permissions().mode();
    if mode & PRIVATE_MASK != 0 {
        return Err(Error::Store(format!(
            "{} is group/world accessible; run `chmod 600 {}`",
            file.display(),
            file.display()
        )));
    }
    Ok(())
}
