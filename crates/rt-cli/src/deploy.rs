//! Argument parsing and the JS bootstrap for `jsrex deploy` and its token
//! tooling (`jsrex deploy keygen`, `jsrex deploy token`).
//!
//! Syntax comes from the registry; this module owns only the cross-field rules
//! (push needs a host and a directory, `--to` needs explicit auth).

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

mod engine;

const DEFAULT_ENTRY: &str = "index.js";
const DEFAULT_TTL: u64 = 900;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Push,
    List,
    Remove,
    Keygen,
    Token,
    Engine,
}

pub struct DeployArgs {
    pub mode: Mode,
    pub dir: Option<String>,
    pub to: Option<String>,
    pub node: Option<String>,
    pub token: Option<String>,
    pub token_file: Option<String>,
    pub token_env: Option<String>,
    pub host: Option<String>,
    pub entry: String,
    pub root: Option<String>,
    pub out: Option<String>,
    pub key: Option<String>,
    pub scope: Vec<String>,
    pub ttl: u64,
    pub issuer: Option<String>,
    pub audience: Option<String>,
    pub context: Option<String>,
    pub from: Option<String>,
    pub graph: Option<String>,
    pub git_ref: Option<String>,
    pub all: bool,
    pub tag: Option<String>,
    pub dry_run: bool,
    pub force: bool,
    pub health: bool,
    pub json: bool,
}

impl Default for DeployArgs {
    fn default() -> Self {
        Self {
            mode: Mode::Push,
            dir: None,
            to: None,
            node: None,
            token: None,
            token_file: None,
            token_env: None,
            host: None,
            entry: DEFAULT_ENTRY.to_string(),
            root: None,
            out: None,
            key: None,
            scope: Vec::new(),
            ttl: DEFAULT_TTL,
            issuer: None,
            audience: None,
            context: None,
            from: None,
            graph: None,
            git_ref: None,
            all: false,
            tag: None,
            dry_run: false,
            force: false,
            health: false,
            json: false,
        }
    }
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<DeployArgs, String> {
    let mut argv = vec!["deploy".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<DeployArgs, String> {
    match parsed.command.path.get(1).copied() {
        Some("keygen") => keygen(&parsed),
        Some("token") => token(&parsed),
        Some("engine") => engine::from_parsed(&parsed),
        _ => push(&parsed),
    }
}

pub fn module(root: &Path, args: &DeployArgs) -> Result<String, String> {
    crate::client::module(
        root,
        &["cli", "deploy.js"],
        "__jsrexDeploy",
        &json_object(args),
    )
}

fn keygen(parsed: &crate::registry::parse::Parsed) -> Result<DeployArgs, String> {
    Ok(DeployArgs {
        mode: Mode::Keygen,
        out: Some(parsed.value("out").unwrap_or(".").to_string()),
        ..DeployArgs::default()
    })
}

fn token(parsed: &crate::registry::parse::Parsed) -> Result<DeployArgs, String> {
    let scope = parsed
        .value("scope")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect();
    Ok(DeployArgs {
        mode: Mode::Token,
        key: Some(
            parsed
                .require_flag("key")
                .map_err(|error| error.to_string())?
                .to_string(),
        ),
        scope,
        ttl: parsed
            .value("ttl")
            .unwrap_or("900")
            .parse()
            .map_err(|_| "`--ttl` needs a number of seconds".to_string())?,
        issuer: parsed.value("issuer").map(str::to_string),
        audience: parsed.value("audience").map(str::to_string),
        ..DeployArgs::default()
    })
}

fn push(parsed: &crate::registry::parse::Parsed) -> Result<DeployArgs, String> {
    let list = parsed.boolean("list");
    let remove = parsed.value("remove").map(str::to_string);
    let mode = if list {
        Mode::List
    } else if remove.is_some() {
        Mode::Remove
    } else {
        Mode::Push
    };
    let context = context(parsed);
    let context_json = context.as_ref().map(|context| context.to_json());
    let host = remove
        .clone()
        .or_else(|| parsed.value("host").map(str::to_string))
        .or_else(|| app_field(&context, |app| app.host.clone()));
    let dir = parsed
        .positional(0)
        .map(str::to_string)
        .or_else(|| app_field(&context, |app| app.dir.clone()));
    if mode == Mode::Push {
        if host.is_none() {
            return Err("deploy needs `--host <HOST>`\n\n`jsrex help deploy`".to_string());
        }
        if dir.is_none() {
            return Err("deploy needs a bundle directory\n\n`jsrex help deploy`".to_string());
        }
    }
    let node = parsed.value("node").map(str::to_string).or_else(|| {
        context
            .as_ref()
            .and_then(|context| context.node.as_ref())
            .and_then(|node| node.name.clone())
    });
    let args = DeployArgs {
        mode,
        dir,
        to: parsed.value("to").map(str::to_string),
        node,
        token: parsed.value("token").map(str::to_string),
        token_file: parsed.value("token-file").map(str::to_string),
        token_env: parsed.value("token-env").map(str::to_string),
        host,
        entry: parsed.value("entry").unwrap_or(DEFAULT_ENTRY).to_string(),
        root: parsed.value("root").map(str::to_string),
        context: context_json,
        ..DeployArgs::default()
    };
    if args.to.is_some() && args.node.is_none() && !has_auth(&args) {
        return Err(
            "deploy needs `--token`, `--token-file`, or `--token-env` (or `--node`)".to_string(),
        );
    }
    Ok(args)
}

pub(super) fn has_auth(args: &DeployArgs) -> bool {
    args.token.is_some() || args.token_file.is_some() || args.token_env.is_some()
}

fn context(parsed: &crate::registry::parse::Parsed) -> Option<crate::context::Context> {
    crate::context::Resolver::from_env().resolve(parsed).ok()
}

fn app_field(
    context: &Option<crate::context::Context>,
    field: impl FnOnce(&crate::context::App) -> Option<String>,
) -> Option<String> {
    context
        .as_ref()
        .and_then(|context| context.app.as_ref())
        .and_then(field)
}

fn json_object(args: &DeployArgs) -> String {
    if args.mode == Mode::Engine {
        return engine::json(args);
    }
    let mut fields = vec![("mode", Some(crate::json::string(mode_name(args.mode))))];
    fields.push(("dir", args.dir.as_deref().map(crate::json::string)));
    fields.push(("to", args.to.as_deref().map(crate::json::string)));
    fields.push(("node", args.node.as_deref().map(crate::json::string)));
    fields.push(("token", args.token.as_deref().map(crate::json::string)));
    fields.push((
        "tokenFile",
        args.token_file.as_deref().map(crate::json::string),
    ));
    fields.push((
        "tokenEnv",
        args.token_env.as_deref().map(crate::json::string),
    ));
    fields.push(("host", args.host.as_deref().map(crate::json::string)));
    fields.push(("entry", Some(crate::json::string(&args.entry))));
    fields.push(("root", args.root.as_deref().map(crate::json::string)));
    fields.push(("out", args.out.as_deref().map(crate::json::string)));
    fields.push(("key", args.key.as_deref().map(crate::json::string)));
    if !args.scope.is_empty() {
        let scopes: Vec<String> = args.scope.iter().map(|s| crate::json::string(s)).collect();
        fields.push(("scope", Some(format!("[{}]", scopes.join(", ")))));
    }
    fields.push(("ttl", Some(args.ttl.to_string())));
    fields.push(("issuer", args.issuer.as_deref().map(crate::json::string)));
    fields.push((
        "audience",
        args.audience.as_deref().map(crate::json::string),
    ));
    fields.push(("context", args.context.clone()));
    crate::json::object(&fields)
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Push => "push",
        Mode::List => "list",
        Mode::Remove => "remove",
        Mode::Keygen => "keygen",
        Mode::Token => "token",
        Mode::Engine => "engine",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn command(list: &[&str]) -> Result<DeployArgs, String> {
        parse(&args(list))
    }

    #[test]
    fn parses_and_rejects_deploy_arguments() {
        assert!(
            matches!(command(&["site", "--to", "u", "--token", "t", "--host", "h"]), Ok(a) if a.dir.as_deref() == Some("site"))
        );
        assert!(
            matches!(command(&["--list", "--to", "u", "--token", "t"]), Ok(a) if a.mode == Mode::List && a.dir.is_none())
        );
        assert!(
            matches!(command(&["--remove", "h", "--to", "u", "--token", "t"]), Ok(a) if a.mode == Mode::Remove && a.host.as_deref() == Some("h"))
        );
        assert!(
            matches!(command(&["site", "--to", "u", "--token-file", "f", "--host", "h"]), Ok(a) if a.token_file.as_deref() == Some("f"))
        );
        assert!(
            matches!(command(&["site", "--to", "u", "--token-env", "V", "--host", "h"]), Ok(a) if a.token_env.as_deref() == Some("V"))
        );
        assert!(command(&["site", "--token", "t", "--host", "h"]).is_ok());
        assert!(command(&["site", "--to", "u", "--host", "h"]).is_err());
        assert!(
            matches!(command(&["site", "--node", "node1", "--host", "h"]), Ok(a) if a.node.as_deref() == Some("node1") && a.to.is_none())
        );
        assert!(
            matches!(command(&["--list", "--node", "node1"]), Ok(a) if a.mode == Mode::List && a.node.as_deref() == Some("node1"))
        );
        assert!(command(&["site", "--host", "h"]).is_ok());
        assert!(
            command(&["site", "--to", "u", "--token", "t", "--host", "h", "--nope", "x"]).is_err()
        );
    }

    #[test]
    fn parses_token_tooling() {
        assert!(
            matches!(command(&["keygen", "--out", "keys"]), Ok(a) if a.mode == Mode::Keygen && a.out.as_deref() == Some("keys"))
        );
        assert!(
            matches!(command(&["token", "--key", "k", "--scope", "a.example,b.example"]), Ok(a) if a.mode == Mode::Token && a.scope.len() == 2 && a.ttl == 900)
        );
        assert!(
            matches!(command(&["token", "--key", "k", "--scope", "*", "--ttl", "60"]), Ok(a) if a.ttl == 60)
        );
        assert!(command(&["token", "--scope", "*", "--ttl", "60"]).is_err());
        assert!(command(&["token", "--key", "k", "--scope", "*", "--ttl", "0"]).is_err());
    }
}
