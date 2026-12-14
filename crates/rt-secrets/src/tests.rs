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
