//! Argument parsing and the JS bootstrap for the temporary probes:
//! `jsrex health`, `jsrex status`, `jsrex attach`.

use std::path::Path;

use crate::registry::parse::Parsed;
#[cfg(test)]
use crate::USAGE;

const DEFAULT_TTL: u64 = 60_000;
const DEFAULT_PORT: u64 = 9229;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Health,
    Status,
    Attach,
}

pub struct ProbeArgs {
    pub verb: Verb,
    pub to: Option<String>,
    pub node: Option<String>,
    pub token: Option<String>,
    pub token_file: Option<String>,
    pub token_env: Option<String>,
    pub root: Option<String>,
    pub app: Option<String>,
    pub ttl: u64,
    pub port: u64,
    pub watch: bool,
    pub json: bool,
}

#[cfg(test)]
#[derive(Default)]
struct Flags {
    to: Option<String>,
    node: Option<String>,
    token: Option<String>,
    token_file: Option<String>,
    token_env: Option<String>,
    root: Option<String>,
    app: Option<String>,
    ttl: Option<u64>,
    port: Option<u64>,
    watch: bool,
    json: bool,
}

#[cfg(test)]
pub fn parse(verb: &str, args: &[String]) -> Result<ProbeArgs, String> {
    let verb = verb_of(verb)?;
    let flags = parse_flags(args)?;
    require_auth(&flags)?;
    if verb == Verb::Attach && flags.app.is_some() && flags.app.as_deref() == Some("") {
        return Err("attach needs a non-empty `--app <HOST>`".to_string());
    }
    Ok(ProbeArgs {
        verb,
        to: flags.to,
        node: flags.node,
        token: flags.token,
        token_file: flags.token_file,
        token_env: flags.token_env,
        root: flags.root,
        app: flags.app,
        ttl: flags.ttl.unwrap_or(DEFAULT_TTL),
        port: flags.port.unwrap_or(DEFAULT_PORT),
        watch: flags.watch,
        json: flags.json,
    })
}

pub fn from_parsed(parsed: Parsed, verb: Verb) -> Result<ProbeArgs, String> {
    let args = ProbeArgs {
        verb,
        to: parsed.value("to").map(str::to_string),
        node: parsed.value("node").map(str::to_string),
        token: parsed.value("token").map(str::to_string),
        token_file: parsed.value("token-file").map(str::to_string),
        token_env: parsed.value("token-env").map(str::to_string),
        root: parsed.value("root").map(str::to_string),
        app: parsed.value("app").map(str::to_string),
        ttl: number_of(parsed.value("ttl"), DEFAULT_TTL, "ttl")?,
        port: number_of(parsed.value("port"), DEFAULT_PORT, "port")?,
        watch: parsed.boolean("watch"),
        json: parsed.boolean("json"),
    };
    validate(&args)?;
    Ok(args)
}

pub fn module(root: &Path, args: &ProbeArgs) -> Result<String, String> {
    crate::client::module(
        root,
        &["cli", "probe.js"],
        "__jsrexProbe",
        &json_object(args),
    )
}

fn validate(args: &ProbeArgs) -> Result<(), String> {
    if args.to.is_some() && args.node.is_none() && !has_auth(args) {
        return Err(
            "probe needs `--token`, `--token-file`, or `--token-env` (or `--node`)".to_string(),
        );
    }
    Ok(())
}

fn number_of(value: Option<&str>, fallback: u64, name: &str) -> Result<u64, String> {
    match value {
        None => Ok(fallback),
        Some(text) => parse_positive(text, name),
    }
}

fn has_auth(args: &ProbeArgs) -> bool {
    args.token.is_some() || args.token_file.is_some() || args.token_env.is_some()
}

#[cfg(test)]
fn verb_of(name: &str) -> Result<Verb, String> {
    match name {
        "health" => Ok(Verb::Health),
        "status" => Ok(Verb::Status),
        "attach" | "debug" => Ok(Verb::Attach),
        other => Err(format!("unknown probe `{other}`\n\n{USAGE}")),
    }
}

#[cfg(test)]
fn require_auth(flags: &Flags) -> Result<(), String> {
    if flags.to.is_some() && flags.node.is_none() && !has_auth_flags(flags) {
        return Err(
            "probe needs `--token`, `--token-file`, or `--token-env` (or `--node`)".to_string(),
        );
    }
    Ok(())
}

#[cfg(test)]
fn has_auth_flags(flags: &Flags) -> bool {
    flags.token.is_some() || flags.token_file.is_some() || flags.token_env.is_some()
}

#[cfg(test)]
fn parse_flags(args: &[String]) -> Result<Flags, String> {
    let mut flags = Flags::default();
    let mut iter = args.iter();
    while let Some(name) = iter.next() {
        match name.as_str() {
            "--to" => flags.to = Some(next(&mut iter, name)?),
            "--node" => flags.node = Some(next(&mut iter, name)?),
            "--token" => flags.token = Some(next(&mut iter, name)?),
            "--token-file" => flags.token_file = Some(next(&mut iter, name)?),
            "--token-env" => flags.token_env = Some(next(&mut iter, name)?),
            "--root" => flags.root = Some(next(&mut iter, name)?),
            "--app" => flags.app = Some(next(&mut iter, name)?),
            "--ttl" => flags.ttl = Some(parse_positive(&next(&mut iter, name)?, name)?),
            "--port" => flags.port = Some(parse_positive(&next(&mut iter, name)?, name)?),
            "--watch" => flags.watch = true,
            "--json" => flags.json = true,
            "--no-json" => flags.json = false,
            other => return Err(format!("unknown flag `{other}`\n\n{USAGE}")),
        }
    }
    Ok(flags)
}

fn parse_positive(value: &str, name: &str) -> Result<u64, String> {
    let number = value
        .parse::<u64>()
        .map_err(|_| format!("`{name}` needs a positive integer, got `{value}`"))?;
    if number == 0 {
        return Err(format!("`{name}` must be at least one"));
    }
    Ok(number)
}

#[cfg(test)]
fn next(iter: &mut std::slice::Iter<'_, String>, name: &str) -> Result<String, String> {
    iter.next()
        .cloned()
        .ok_or_else(|| format!("`{name}` needs a value\n\n{USAGE}"))
}

fn json_object(args: &ProbeArgs) -> String {
    let fields = vec![
        ("verb", Some(crate::json::string(verb_name(args.verb)))),
        ("to", args.to.as_deref().map(crate::json::string)),
        ("node", args.node.as_deref().map(crate::json::string)),
        ("token", args.token.as_deref().map(crate::json::string)),
        (
            "tokenFile",
            args.token_file.as_deref().map(crate::json::string),
        ),
        (
            "tokenEnv",
            args.token_env.as_deref().map(crate::json::string),
        ),
        ("root", args.root.as_deref().map(crate::json::string)),
        ("app", args.app.as_deref().map(crate::json::string)),
        ("ttl", Some(args.ttl.to_string())),
        ("port", Some(args.port.to_string())),
        ("watch", Some(args.watch.to_string())),
        ("json", Some(args.json.to_string())),
    ];
    crate::json::object(&fields)
}

fn verb_name(verb: Verb) -> &'static str {
    match verb {
        Verb::Health => "health",
        Verb::Status => "status",
        Verb::Attach => "attach",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_each_verb() {
        assert!(
            matches!(parse("health", &args(&["--to", "u", "--token", "t"])), Ok(a) if a.verb == Verb::Health)
        );
        assert!(
            matches!(parse("status", &args(&["--to", "u", "--token", "t"])), Ok(a) if a.verb == Verb::Status)
        );
        assert!(
            matches!(parse("attach", &args(&["--to", "u", "--token", "t", "--app", "a"])), Ok(a) if a.app.as_deref() == Some("a"))
        );
        assert!(parse("nope", &[]).is_err());
    }

    #[test]
    fn requires_auth_for_a_direct_url() {
        assert!(parse("status", &args(&["--to", "https://x"])).is_err());
        assert!(parse("status", &args(&["--to", "https://x", "--token-file", "f"])).is_ok());
        assert!(parse("status", &args(&["--node", "node1"])).is_ok());
    }

    #[test]
    fn defaults_ttl_and_port() {
        let parsed = parse("status", &args(&["--node", "node1", "--watch"])).unwrap();
        assert_eq!(parsed.ttl, DEFAULT_TTL);
        assert_eq!(parsed.port, DEFAULT_PORT);
        assert!(parsed.watch);
    }

    #[test]
    fn rejects_zero_values() {
        assert!(parse("status", &args(&["--node", "node1", "--ttl", "0"])).is_err());
        assert!(parse("attach", &args(&["--node", "node1", "--port", "0"])).is_err());
    }
}
