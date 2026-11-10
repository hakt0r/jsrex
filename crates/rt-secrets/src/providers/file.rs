use std::path::Path;

use crate::error::{Error, Result};
use crate::masterkey;
use crate::store;

pub fn available() -> bool {
    true
}

pub fn wrap(dir: &Path, raw_hex: &str) -> Result<Option<String>> {
    store::write_masterkey(dir, raw_hex)?;
    Ok(None)
}

pub fn unwrap(dir: &Path) -> Result<Vec<u8>> {
    let Some(value) = store::read_masterkey(dir)? else {
        return Err(Error::Provider(format!(
            "no master key in {}; run `jsrex secrets migrate file`",
            dir.display()
        )));
    };
    masterkey::from_hex(&value)
}

pub fn cleanup(dir: &Path) -> Result<()> {
    store::remove_masterkey(dir)
}
