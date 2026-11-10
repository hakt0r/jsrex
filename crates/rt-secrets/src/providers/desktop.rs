use crate::error::{Error, Result};
use crate::masterkey;
use crate::platform;
use crate::process::{self, CommandSpec, Run};

const PROGRAM: &str = "secret-tool";
const SERVICE: &str = "service";
const SERVICE_NAME: &str = "jsrex";
const NAME: &str = "name";
const KEY_NAME: &str = "masterkey";
const LABEL: &str = "--label=jsrex master key";

pub const MARKER: &str = "secret-tool";

pub fn available(run: Run) -> bool {
    process::succeeds(run, PROGRAM, &["--help"]) && platform::session_bus_present()
}

pub fn wrap(run: Run, raw_hex: &str) -> Result<String> {
    process::must_succeed(
        run,
        &CommandSpec {
            program: PROGRAM,
            args: &["store", LABEL, SERVICE, SERVICE_NAME, NAME, KEY_NAME],
            input: Some(raw_hex),
        },
    )?;
    Ok(MARKER.to_string())
}

pub fn unwrap(run: Run) -> Result<Vec<u8>> {
    let output = process::must_succeed(
        run,
        &CommandSpec {
            program: PROGRAM,
            args: &["lookup", SERVICE, SERVICE_NAME, NAME, KEY_NAME],
            input: None,
        },
    )?;
    let value = output.stdout.trim();
    if value.is_empty() {
        return Err(Error::Provider(
            "desktop keyring has no jsrex master key".into(),
        ));
    }
    masterkey::from_hex(value)
}

pub fn cleanup(run: Run) {
    let _ = run(&CommandSpec {
        program: PROGRAM,
        args: &["clear", SERVICE, SERVICE_NAME, NAME, KEY_NAME],
        input: None,
    });
}
