//! Encrypted secret storage.
//!
//! One `secrets.json` per `$JSREX_STATE_DIR`, values sealed with AES-256-GCM
//! under a master key that is wrapped by `systemd-creds`, the desktop keyring,
//! or a 0600 file. `plaintext` is accepted only when requested explicitly.
//! Provider selection is the store's own `scope`, then an explicit provider,
//! then first-available detection; a selected provider that fails is an error,
//! never a silent downgrade. No secret value is read from the environment.

mod error;
mod masterkey;
mod platform;
mod process;
mod provider;
mod providers;
mod store;

pub mod plugin;

pub use error::{Error, Result};
pub use process::Run;
pub use provider::Provider;
pub use store::state_dir;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::process::run as real_run;
use crate::store::Store;

#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub provider: String,
    pub plugins: Vec<String>,
    pub count: usize,
    pub dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub name: String,
    pub value: String,
}

#[derive(Clone)]
pub struct Secrets {
    root: Option<PathBuf>,
    provider: Option<Provider>,
    run: Run,
}

impl Default for Secrets {
    fn default() -> Self {
        Self::new()
    }
}

impl Secrets {
    pub fn new() -> Self {
        Self {
            root: state_dir().ok(),
            provider: None,
            run: real_run,
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
            provider: None,
            run: real_run,
        }
    }

    pub fn with_provider(mut self, provider: Provider) -> Self {
        self.provider = Some(provider);
        self
    }

    pub fn with_runner(mut self, run: Run) -> Self {
        self.run = run;
        self
    }

    pub fn info(&self) -> Result<Info> {
        let dir = self.dir()?;
        let store = store::read(dir)?;
        let provider = self.select(&store)?;
        Ok(Info {
            provider: provider.scope().to_string(),
            plugins: Provider::all()
                .iter()
                .map(|p| p.scope().to_string())
                .collect(),
            count: store.keys.len(),
            dir: dir.display().to_string(),
        })
    }

    pub fn list(&self, decrypt: bool) -> Result<Vec<Entry>> {
        let opened = self.open(false)?;
        opened
            .store
            .keys
            .iter()
            .map(|(name, stored)| {
                let value = if decrypt {
                    masterkey::decrypt(&opened.key, stored)?
                } else {
                    display(stored)
                };
                Ok(Entry {
                    name: name.clone(),
                    value,
                })
            })
            .collect()
    }

    pub fn get(&self, name: &str) -> Result<Option<String>> {
        let opened = self.open(false)?;
        let Some(stored) = opened.store.keys.get(name) else {
            return Ok(None);
        };
        Ok(Some(masterkey::decrypt(&opened.key, stored)?))
    }

    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(Error::Store("secret name must not be empty".into()));
        }
        let opened = self.open(true)?;
        let stored = if opened.provider.is_plaintext() {
            value.to_string()
        } else {
            masterkey::encrypt(&opened.key, value)?
        };
        let mut next = opened.store;
        next.keys.insert(name.to_string(), stored);
        store::write(self.dir()?, &next)
    }

    pub fn remove(&self, name: &str) -> Result<bool> {
        let opened = self.open(false)?;
        let mut next = opened.store;
        let removed = next.keys.remove(name).is_some();
        if removed {
            store::write(self.dir()?, &next)?;
        }
        Ok(removed)
    }

    pub fn migrate(&self, target: Provider) -> Result<()> {
        let dir = self.dir()?;
        let store = store::read(dir)?;
        let source = self.source_of(&store)?;
        if store.scope.as_deref() == Some(target.scope()) {
            return Ok(());
        }
        if !target.available(self.run) {
            return Err(Error::Provider(format!(
                "{} provider is not available",
                target.scope()
            )));
        }
        let plain = decrypt_all(&store, source, self.run, dir)?;
        let (key, marker) = target.create_key(self.run, dir)?;
        let keys = encrypt_all(plain, &key, target)?;
        let next = Store {
            version: 1,
            scope: Some(target.scope().to_string()),
            masterkey: marker,
            keys,
        };
        store::write(dir, &next)?;
        if source != target {
            source.cleanup(self.run, dir);
        }
        Ok(())
    }

    fn dir(&self) -> Result<&Path> {
        self.root
            .as_deref()
            .ok_or_else(|| Error::Store("no state directory (set JSREX_STATE_DIR)".into()))
    }

    fn source_of(&self, store: &Store) -> Result<Provider> {
        match store.scope.as_deref() {
            Some(scope) => Provider::parse(scope)
                .ok_or_else(|| Error::Provider(format!("unknown secrets provider `{scope}`"))),
            None => Ok(self.provider.unwrap_or_else(|| Provider::detect(self.run))),
        }
    }

    fn select(&self, store: &Store) -> Result<Provider> {
        if let Some(scope) = store.scope.as_deref() {
            if let Some(explicit) = self.provider {
                if explicit.scope() != scope {
                    return Err(conflict(scope, explicit));
                }
            }
            return Provider::parse(scope)
                .ok_or_else(|| Error::Provider(format!("unknown secrets provider `{scope}`")));
        }
        if let Some(explicit) = self.provider {
            require_available(explicit, self.run)?;
            return Ok(explicit);
        }
        Ok(Provider::detect(self.run))
    }

    fn open(&self, create: bool) -> Result<Opened> {
        let dir = self.dir()?;
        let mut store = store::read(dir)?;
        let provider = self.select(&store)?;
        if store.scope.is_none() {
            return self.begin(&dir, store, provider, create);
        }
        if provider.is_plaintext() {
            return Ok(Opened {
                provider,
                key: Vec::new(),
                store,
            });
        }
        if missing_key(provider, dir, &store)? {
            if !create {
                return if store.keys.is_empty() {
                    Ok(Opened {
                        provider,
                        key: Vec::new(),
                        store,
                    })
                } else {
                    let key = provider.load_key(self.run, dir, &store)?;
                    Ok(Opened {
                        provider,
                        key,
                        store,
                    })
                };
            }
            if !store.keys.is_empty() {
                return Err(Error::Provider(format!(
                    "{} store has keys but no master key; run `jsrex secrets migrate {}`",
                    provider.scope(),
                    provider.scope()
                )));
            }
            let (key, marker) = provider.create_key(self.run, dir)?;
            store.masterkey = marker;
            return Ok(Opened {
                provider,
                key,
                store,
            });
        }
        if !create && store.keys.is_empty() {
            return Ok(Opened {
                provider,
                key: Vec::new(),
                store,
            });
        }
        let key = provider.load_key(self.run, dir, &store)?;
        Ok(Opened {
            provider,
            key,
            store,
        })
    }

    fn begin(
        &self,
        dir: &Path,
        mut store: Store,
        provider: Provider,
        create: bool,
    ) -> Result<Opened> {
        require_available(provider, self.run)?;
        if !create {
            return Ok(Opened {
                provider,
                key: Vec::new(),
                store,
            });
        }
        let (key, marker) = provider.create_key(self.run, dir)?;
        store.scope = Some(provider.scope().to_string());
        store.masterkey = marker;
        Ok(Opened {
            provider,
            key,
            store,
        })
    }
}

struct Opened {
    provider: Provider,
    key: Vec<u8>,
    store: Store,
}

fn require_available(provider: Provider, run: Run) -> Result<()> {
    if provider.is_plaintext() || provider.available(run) {
        return Ok(());
    }
    Err(Error::Provider(format!(
        "{} provider is not available on this system",
        provider.scope()
    )))
}

fn conflict(scope: &str, explicit: Provider) -> Error {
    Error::Provider(format!(
        "store uses {scope}; run `jsrex secrets migrate {}`",
        explicit.scope()
    ))
}

fn missing_key(provider: Provider, dir: &Path, store: &Store) -> Result<bool> {
    match provider {
        Provider::SystemdUser | Provider::SystemdSystem | Provider::Desktop => {
            Ok(store.masterkey.is_none())
        }
        Provider::File => Ok(store::read_masterkey(dir)?.is_none()),
        Provider::Plaintext => Ok(false),
    }
}

fn display(value: &str) -> String {
    if masterkey::is_encrypted(value) {
        value.to_string()
    } else {
        "***".to_string()
    }
}

fn decrypt_all(
    store: &Store,
    provider: Provider,
    run: Run,
    dir: &Path,
) -> Result<BTreeMap<String, String>> {
    if store.keys.is_empty() || provider.is_plaintext() {
        return Ok(store.keys.clone());
    }
    let key = provider.load_key(run, dir, store)?;
    store
        .keys
        .iter()
        .map(|(name, value)| Ok((name.clone(), masterkey::decrypt(&key, value)?)))
        .collect()
}

fn encrypt_all(
    plain: BTreeMap<String, String>,
    key: &[u8],
    provider: Provider,
) -> Result<BTreeMap<String, String>> {
    plain
        .into_iter()
        .map(|(name, value)| {
            let stored = if provider.is_plaintext() {
                value
            } else {
                masterkey::encrypt(key, &value)?
            };
            Ok((name, stored))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::{CommandSpec, Output};
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "jsrex-secrets-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn echo_run(spec: &CommandSpec<'_>) -> Result<Output> {
        Ok(Output {
            stdout: spec.input.unwrap_or_default().to_string(),
            stderr: String::new(),
            code: Some(0),
            success: true,
        })
    }

    fn failing_run(_: &CommandSpec<'_>) -> Result<Output> {
        Ok(Output {
            stdout: String::new(),
            stderr: "unavailable".to_string(),
            code: Some(1),
            success: false,
        })
    }

    #[test]
    fn masterkey_round_trip_and_passthrough() {
        let key = masterkey::random_key().unwrap();
        let sealed = masterkey::encrypt(&key, "s3cret").unwrap();
        assert!(sealed.starts_with("v1/"));
        assert_eq!(masterkey::decrypt(&key, &sealed).unwrap(), "s3cret");
        assert_eq!(masterkey::decrypt(&key, "plain").unwrap(), "plain");
        let other = masterkey::random_key().unwrap();
        assert!(masterkey::decrypt(&other, &sealed).is_err());
    }

    #[test]
    fn plaintext_store_round_trip_and_masked_list() {
        let dir = temp_dir("plaintext");
        let secrets = Secrets::at(&dir).with_provider(Provider::Plaintext);
        secrets.set("k", "v").unwrap();
        assert_eq!(secrets.get("k").unwrap().as_deref(), Some("v"));
        assert_eq!(secrets.list(false).unwrap()[0].value, "***");
        assert_eq!(secrets.list(true).unwrap()[0].value, "v");
        assert!(secrets.remove("k").unwrap());
        assert!(!secrets.remove("k").unwrap());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn file_store_round_trip() {
        let dir = temp_dir("file");
        let secrets = Secrets::at(&dir).with_provider(Provider::File);
        secrets.set("k", "v").unwrap();
        assert_eq!(secrets.get("k").unwrap().as_deref(), Some("v"));
        assert!(store::read_masterkey(&dir).unwrap().is_some());
        assert_eq!(secrets.info().unwrap().provider, "file");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn migration_reencrypts_and_switches_scope() {
        let dir = temp_dir("migrate");
        let secrets = Secrets::at(&dir).with_provider(Provider::Plaintext);
        secrets.set("a", "one").unwrap();
        secrets.set("b", "two").unwrap();
        secrets.migrate(Provider::File).unwrap();
        let file_store = store::read(&dir).unwrap();
        assert_eq!(file_store.scope.as_deref(), Some("file"));
        assert!(file_store
            .keys
            .values()
            .all(|value| masterkey::is_encrypted(value)));
        let reader = Secrets::at(&dir);
        assert_eq!(reader.get("a").unwrap().as_deref(), Some("one"));
        reader.migrate(Provider::Plaintext).unwrap();
        assert_eq!(
            store::read(&dir).unwrap().scope.as_deref(),
            Some("plaintext")
        );
        assert_eq!(reader.get("b").unwrap().as_deref(), Some("two"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn systemd_wrap_and_unwrap_use_the_same_credential_name() {
        let dir = temp_dir("systemd");
        let (raw, marker) = Provider::SystemdUser.create_key(echo_run, &dir).unwrap();
        let store = Store {
            version: 1,
            scope: Some("systemd/user".to_string()),
            masterkey: marker,
            keys: BTreeMap::new(),
        };
        let loaded = Provider::SystemdUser
            .load_key(echo_run, &dir, &store)
            .unwrap();
        assert_eq!(loaded, raw);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn explicit_provider_failure_is_hard() {
        let dir = temp_dir("hardfail");
        let secrets = Secrets::at(&dir)
            .with_provider(Provider::SystemdUser)
            .with_runner(failing_run);
        assert!(secrets.set("k", "v").is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn refuses_group_or_world_readable_store() {
        let dir = temp_dir("mode");
        let file = store::secrets_file(&dir);
        std::fs::write(&file, "{\"version\":1,\"keys\":{}}").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(store::read(&dir).is_err());
        std::fs::remove_dir_all(dir).ok();
    }
}
