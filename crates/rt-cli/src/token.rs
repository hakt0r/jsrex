//! Argument parsing and the JS bootstrap for `jsrex token`.
//!
//! Flags, enums and required fields come from the command registry; the only
//! adapter rule left is "mint needs a preset or a scope".

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

const DEFAULT_TTL: u64 = 86_400;

pub struct TokenArgs {
    pub verb: String,
    pub node: Option<String>,
    pub preset: Option<String>,
    pub scope: Option<String>,
    pub hosts: Option<String>,
    pub ttl: u64,
    pub kind: Option<String>,
    pub json: bool,
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<TokenArgs, String> {
    let mut argv = vec!["token".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<TokenArgs, String> {
    let parsed_args = TokenArgs {
        verb: parsed.command.path[1].to_string(),
        node: parsed.positional(0).map(str::to_string),
        preset: parsed.value("preset").map(str::to_string),
        scope: parsed.value("scope").map(str::to_string),
        hosts: parsed.value("hosts").map(str::to_string),
        ttl: parse_ttl(parsed.value("ttl"), DEFAULT_TTL)?,
        kind: parsed.value("kind").map(str::to_string),
        json: parsed.boolean("json"),
    };
    require_scope(&parsed_args)?;
    Ok(parsed_args)
}

pub fn module(root: &Path, args: &TokenArgs) -> Result<String, String> {
    crate::client::module(
        root,
        &["cli", "token.js"],
        "__jsrexToken",
        &json_object(args),
    )
}

fn require_scope(args: &TokenArgs) -> Result<(), String> {
    if args.verb == "mint" && args.preset.is_none() && args.scope.is_none() {
        return Err(
            "token mint needs `--preset` or `--scope`\n\n`jsrex help token mint`".to_string(),
        );
    }
    Ok(())
}

fn parse_ttl(value: Option<&str>, fallback: u64) -> Result<u64, String> {
    match value {
        Some(value) => value
            .parse()
            .map_err(|_| format!("`--ttl` needs a number of seconds, got `{value}`")),
        None => Ok(fallback),
    }
}

fn json_object(args: &TokenArgs) -> String {
    let mut fields = vec![("verb", Some(crate::json::string(&args.verb)))];
    fields.push(("node", args.node.as_deref().map(crate::json::string)));
    fields.push(("preset", args.preset.as_deref().map(crate::json::string)));
    fields.push(("scope", args.scope.as_deref().map(crate::json::string)));
    fields.push(("hosts", args.hosts.as_deref().map(crate::json::string)));
    fields.push(("ttl", Some(args.ttl.to_string())));
    fields.push(("kind", args.kind.as_deref().map(crate::json::string)));
    if args.json {
        fields.push(("json", Some("true".to_string())));
    }
    crate::json::object(&fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn parsed(list: &[&str]) -> Result<TokenArgs, String> {
        parse(&args(list))
    }

    #[test]
    fn parses_mint_with_preset() {
        assert!(matches!(
            parsed(&["mint", "node1", "--preset", "cloud", "--ttl", "600", "--json"]),
            Ok(a) if a.node.as_deref() == Some("node1")
                && a.preset.as_deref() == Some("cloud")
                && a.ttl == 600
                && a.json
        ));
    }

    #[test]
    fn parses_mint_with_scope_and_hosts() {
        assert!(matches!(
            parsed(&["mint", "node1", "--scope", "cloud:read,cloud:write"]),
            Ok(a) if a.scope.as_deref() == Some("cloud:read,cloud:write")
                && a.preset.is_none()
        ));
        assert!(matches!(
            parsed(&["mint", "node1", "--preset", "deploy", "--hosts", "a.example,b.example"]),
            Ok(a) if a.hosts.as_deref() == Some("a.example,b.example")
        ));
    }

    #[test]
    fn parses_list() {
        assert!(matches!(parsed(&["list"]), Ok(a) if a.node.is_none()));
        assert!(
            matches!(parsed(&["list", "node1", "--json"]), Ok(a) if a.node.as_deref() == Some("node1") && a.json)
        );
    }

    #[test]
    fn parses_refresh_rm_path() {
        assert!(matches!(
            parsed(&["refresh", "node1", "--kind", "cloud", "--ttl", "120"]),
            Ok(a) if a.kind.as_deref() == Some("cloud") && a.ttl == 120
        ));
        assert!(matches!(
            parsed(&["rm", "node1", "--kind", "deploy"]),
            Ok(a) if a.kind.as_deref() == Some("deploy")
        ));
        assert!(matches!(
            parsed(&["path", "node1", "--kind", "certs"]),
            Ok(a) if a.kind.as_deref() == Some("certs")
        ));
    }

    #[test]
    fn rejects_missing_node() {
        assert!(parsed(&["mint", "--preset", "cloud"]).is_err());
        assert!(parsed(&["refresh", "--kind", "cloud"]).is_err());
        assert!(parsed(&["rm", "--kind", "cloud"]).is_err());
        assert!(parsed(&["path", "--kind", "cloud"]).is_err());
    }

    #[test]
    fn rejects_missing_scope_or_preset() {
        assert!(parsed(&["mint", "node1"]).is_err());
        assert!(parsed(&["mint", "node1", "--preset", "nope"]).is_err());
    }

    #[test]
    fn rejects_missing_kind() {
        assert!(parsed(&["refresh", "node1"]).is_err());
        assert!(parsed(&["rm", "node1"]).is_err());
        assert!(parsed(&["path", "node1"]).is_err());
    }

    #[test]
    fn rejects_unknown_flags_and_verbs() {
        assert!(parsed(&["mint", "node1", "--preset", "cloud", "--nope"]).is_err());
        assert!(parsed(&["frobnicate", "node1"]).is_err());
        assert!(parsed(&[]).is_err());
    }

    #[test]
    fn rejects_bad_ttl() {
        assert!(parsed(&["mint", "node1", "--preset", "cloud", "--ttl", "soon"]).is_err());
        assert!(parsed(&["mint", "node1", "--preset", "cloud", "--ttl", "0"]).is_err());
    }

    #[test]
    fn rejects_extra_positionals() {
        assert!(parsed(&["mint", "node1", "extra", "--preset", "cloud"]).is_err());
        assert!(parsed(&["list", "node1", "extra"]).is_err());
    }

    #[test]
    fn json_object_carries_the_options() {
        let parsed = parsed(&["mint", "node1", "--preset", "cloud", "--json"]).expect("parse");
        let text = json_object(&parsed);
        assert!(text.contains("\"verb\": \"mint\""));
        assert!(text.contains("\"node\": \"node1\""));
        assert!(text.contains("\"preset\": \"cloud\""));
        assert!(text.contains("\"json\": true"));
    }
}
