use crate::error::{Error, Result};
use crate::masterkey;
use crate::platform;
use crate::process::{self, CommandSpec, Run};

const PROGRAM: &str = "systemd-creds";
const NAME: &str = "--name=jsrex-secrets";

pub fn available(run: Run, user: bool) -> bool {
    if !process::succeeds(run, PROGRAM, &["--version"]) {
        return false;
    }
    !user || platform::user_manager_present()
}

pub fn wrap(run: Run, user: bool, raw_hex: &str) -> Result<String> {
    let args = args(user, "encrypt");
    let output = process::must_succeed(run, &spec(&args, Some(raw_hex)))?;
    Ok(strip_whitespace(&output.stdout))
}

pub fn unwrap(run: Run, user: bool, wrapped: &str) -> Result<Vec<u8>> {
    if wrapped.trim().is_empty() {
        return Err(Error::Provider("systemd master key is empty".into()));
    }
    let args = args(user, "decrypt");
    let output = process::must_succeed(run, &spec(&args, Some(wrapped)))?;
    masterkey::from_hex(output.stdout.trim())
}

fn args<'a>(user: bool, mode: &'a str) -> Vec<&'a str> {
    if user {
        vec!["--user", NAME, mode, "-", "-"]
    } else {
        vec![NAME, mode, "-", "-"]
    }
}

fn spec<'a>(args: &'a [&'a str], input: Option<&'a str>) -> CommandSpec<'a> {
    CommandSpec {
        program: PROGRAM,
        args,
        input,
    }
}

fn strip_whitespace(text: &str) -> String {
    text.split_whitespace().collect()
}
