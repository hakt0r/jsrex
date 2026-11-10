use std::io::Write;
use std::process::{Command, Stdio};

use crate::error::{Error, Result};

/// One short-lived credential tool invocation (`systemd-creds`, `secret-tool`).
///
/// These are control-plane helpers, not the runtime data path, so a plain
/// `std::process::Command` is the right tool: the crate stays engine-free and
/// no ring op is involved.
pub struct CommandSpec<'a> {
    pub program: &'a str,
    pub args: &'a [&'a str],
    pub input: Option<&'a str>,
}

pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
    pub success: bool,
}

pub type Run = fn(&CommandSpec<'_>) -> Result<Output>;

pub fn run(spec: &CommandSpec<'_>) -> Result<Output> {
    let mut command = Command::new(spec.program);
    command
        .args(spec.args)
        .stdin(if spec.input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| Error::Process {
        program: spec.program.to_string(),
        code: None,
        stderr: error.to_string(),
    })?;
    write_input(&mut child, spec.input)?;
    let output = child.wait_with_output()?;
    Ok(Output {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        code: output.status.code(),
        success: output.status.success(),
    })
}

fn write_input(child: &mut std::process::Child, input: Option<&str>) -> Result<()> {
    let Some(input) = input else {
        return Ok(());
    };
    let Some(mut stdin) = child.stdin.take() else {
        return Ok(());
    };
    stdin.write_all(input.as_bytes())?;
    Ok(())
}

pub fn succeeds(run: Run, program: &str, args: &[&str]) -> bool {
    match run(&CommandSpec {
        program,
        args,
        input: None,
    }) {
        Ok(output) => output.success,
        Err(_) => false,
    }
}

pub fn must_succeed(run: Run, spec: &CommandSpec<'_>) -> Result<Output> {
    let output = run(spec)?;
    if output.success {
        return Ok(output);
    }
    Err(Error::Process {
        program: spec.program.to_string(),
        code: output.code,
        stderr: output.stderr,
    })
}
