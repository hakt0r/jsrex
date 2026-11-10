use std::path::Path;

use crate::error::{Error, Result};
use crate::masterkey;
use crate::platform;
use crate::process::Run;
use crate::providers::{desktop, file, plaintext, systemd};
use crate::store::Store;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    SystemdUser,
    SystemdSystem,
    Desktop,
    File,
    Plaintext,
}

impl Provider {
    pub fn scope(self) -> &'static str {
        match self {
            Self::SystemdUser => "systemd/user",
            Self::SystemdSystem => "systemd/system",
            Self::Desktop => "desktop",
            Self::File => "file",
            Self::Plaintext => plaintext::SCOPE,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::all()
            .iter()
            .copied()
            .find(|provider| provider.scope() == text)
    }

    pub fn all() -> &'static [Provider] {
        &[
            Self::SystemdUser,
            Self::SystemdSystem,
            Self::Desktop,
            Self::File,
            Self::Plaintext,
        ]
    }

    pub fn is_plaintext(self) -> bool {
        matches!(self, Self::Plaintext)
    }

    pub fn available(self, run: Run) -> bool {
        match self {
            Self::SystemdUser => systemd::available(run, true),
            Self::SystemdSystem => platform::is_root() && systemd::available(run, false),
            Self::Desktop => desktop::available(run),
            Self::File => file::available(),
            Self::Plaintext => true,
        }
    }

    pub fn detect(run: Run) -> Self {
        if platform::is_root() {
            if Self::SystemdSystem.available(run) {
                return Self::SystemdSystem;
            }
        } else if Self::SystemdUser.available(run) {
            return Self::SystemdUser;
        }
        if Self::Desktop.available(run) {
            return Self::Desktop;
        }
        Self::File
    }

    pub fn create_key(self, run: Run, dir: &Path) -> Result<(Vec<u8>, Option<String>)> {
        if self.is_plaintext() {
            return Ok((Vec::new(), None));
        }
        let raw = masterkey::random_key()?;
        let hex = masterkey::to_hex(&raw);
        match self {
            Self::SystemdUser => Ok((raw, Some(systemd::wrap(run, true, &hex)?))),
            Self::SystemdSystem => Ok((raw, Some(systemd::wrap(run, false, &hex)?))),
            Self::Desktop => Ok((raw, Some(desktop::wrap(run, &hex)?))),
            Self::File => {
                file::wrap(dir, &hex)?;
                Ok((raw, None))
            }
            Self::Plaintext => Ok((Vec::new(), None)),
        }
    }

    pub fn load_key(self, run: Run, dir: &Path, store: &Store) -> Result<Vec<u8>> {
        match self {
            Self::SystemdUser => systemd::unwrap(run, true, required(store)?),
            Self::SystemdSystem => systemd::unwrap(run, false, required(store)?),
            Self::Desktop => desktop::unwrap(run),
            Self::File => file::unwrap(dir),
            Self::Plaintext => Ok(Vec::new()),
        }
    }

    pub fn cleanup(self, run: Run, dir: &Path) {
        match self {
            Self::Desktop => desktop::cleanup(run),
            Self::File => {
                let _ = file::cleanup(dir);
            }
            _ => {}
        }
    }
}

fn required(store: &Store) -> Result<&str> {
    store.masterkey.as_deref().ok_or_else(|| {
        Error::Provider(format!(
            "{} store has no wrapped master key; run `jsrex secrets migrate {}`",
            store.scope.as_deref().unwrap_or("secret"),
            store.scope.as_deref().unwrap_or("file")
        ))
    })
}
