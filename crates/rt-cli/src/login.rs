//! Argument parsing and the JS bootstrap for `jsrex login`.

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

pub struct LoginArgs {
    pub host: Option<String>,
    pub engine: Option<String>,
    pub print: bool,
    pub open: bool,
    pub timeout: Option<u64>,
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<LoginArgs, String> {
    let mut argv = vec!["login".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<LoginArgs, String> {
    Ok(LoginArgs {
        host: parsed.positional(0).map(str::to_string),
        engine: parsed.value("engine").map(str::to_string),
        print: parsed.boolean("print"),
        open: !parsed.boolean("no-open"),
        timeout: parsed.value("timeout").and_then(|value| value.parse().ok()),
    })
}

pub fn module(root: &Path, args: &LoginArgs) -> Result<String, String> {
    crate::client::module(
        root,
        &["cli", "login.js"],
        "__jsrexLogin",
        &json_object(args),
    )
}

fn json_object(args: &LoginArgs) -> String {
    let mut fields = vec![
        ("host", args.host.as_deref().map(crate::json::string)),
        ("engine", args.engine.as_deref().map(crate::json::string)),
        ("timeout", args.timeout.map(|seconds| seconds.to_string())),
    ];
    if args.print {
        fields.push(("print", Some("true".to_string())));
    }
    fields.push(("open", Some(args.open.to_string())));
    crate::json::object(&fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_host() {
        assert!(matches!(
            parse(&args(&["containers.hazel.example"])),
            Ok(a) if a.host.as_deref() == Some("containers.hazel.example") && a.open && !a.print
        ));
    }

    #[test]
    fn parses_engine_and_print() {
        assert!(matches!(
            parse(&args(&["--engine", "docker", "--print"])),
            Ok(a) if a.engine.as_deref() == Some("docker") && a.print && a.host.is_none()
        ));
    }

    #[test]
    fn defaults_leave_host_to_the_js_side() {
        let parsed = parse(&args(&[])).expect("parses");
        assert!(parsed.host.is_none());
        assert!(parsed.engine.is_none());
        assert!(parsed.open);
        assert!(!parsed.print);
        assert!(parsed.timeout.is_none());
    }

    #[test]
    fn parses_no_open_and_timeout() {
        assert!(matches!(
            parse(&args(&["--no-open", "--timeout", "30"])),
            Ok(a) if !a.open && a.timeout == Some(30)
        ));
    }
}
