//! Argument parsing and the JS bootstrap for `jsrex node`.
//!
//! Syntax comes from the command registry; this module maps the parsed command
//! to the node handler's typed options.

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Add,
    List,
    Show,
    Use,
    Test,
    Sync,
    Apply,
    Rename,
    Rm,
}

pub struct NodeArgs {
    pub verb: Verb,
    pub name: Option<String>,
    pub operands: Vec<String>,
    pub url: Option<String>,
    pub ssh: Option<String>,
    pub remote_jsrex: Option<String>,
    pub signing_key: Option<String>,
    pub deploy_root: Option<String>,
    pub cloud_root: Option<String>,
    pub v4: Option<String>,
    pub v6: Option<String>,
    pub mesh_v4: Option<String>,
    pub mesh_v6: Option<String>,
    pub dynamic: bool,
    pub rdns: Option<String>,
    pub aliases: Vec<String>,
    pub default: bool,
    pub local: bool,
    pub purge: bool,
    pub force: bool,
    pub json: bool,
    pub dry_run: bool,
    pub test: bool,
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<NodeArgs, String> {
    let mut argv = vec!["node".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<NodeArgs, String> {
    let verb = verb_of(&parsed.command.path[1])?;
    let positionals: Vec<String> = parsed
        .positionals
        .iter()
        .map(|value| value.to_string())
        .collect();
    let mut name = positionals.first().cloned();
    if matches!(verb, Verb::Test | Verb::Sync | Verb::Apply) {
        let context = crate::context::Resolver::from_env().resolve(&parsed).ok();
        if let Some(node) = context.and_then(|context| context.node) {
            name = node.name.or(name);
        }
    }
    Ok(NodeArgs {
        verb,
        name,
        operands: positionals.iter().skip(1).cloned().collect(),
        url: parsed.value("url").map(str::to_string),
        ssh: parsed.value("ssh").map(str::to_string),
        remote_jsrex: parsed.value("remote-jsrex").map(str::to_string),
        signing_key: parsed.value("signing-key").map(str::to_string),
        deploy_root: parsed.value("deploy-root").map(str::to_string),
        cloud_root: parsed.value("cloud-root").map(str::to_string),
        v4: parsed.value("v4").map(str::to_string),
        v6: parsed.value("v6").map(str::to_string),
        mesh_v4: parsed.value("mesh-v4").map(str::to_string),
        mesh_v6: parsed.value("mesh-v6").map(str::to_string),
        dynamic: parsed.boolean("dynamic"),
        rdns: parsed.value("rdns").map(str::to_string),
        aliases: parsed
            .values("alias")
            .into_iter()
            .map(str::to_string)
            .collect(),
        default: parsed.boolean("default"),
        local: parsed.boolean("local"),
        purge: parsed.boolean("purge"),
        force: parsed.boolean("force"),
        json: parsed.boolean("json"),
        dry_run: parsed.boolean("dry-run"),
        test: verb == Verb::Test,
    })
}

pub fn module(root: &Path, args: &NodeArgs) -> Result<String, String> {
    crate::client::module(root, &["cli", "node.js"], "__jsrexNode", &json_object(args))
}

fn verb_of(name: &str) -> Result<Verb, String> {
    match name {
        "add" => Ok(Verb::Add),
        "list" => Ok(Verb::List),
        "show" => Ok(Verb::Show),
        "use" => Ok(Verb::Use),
        "test" => Ok(Verb::Test),
        "sync" => Ok(Verb::Sync),
        "apply" => Ok(Verb::Apply),
        "rename" => Ok(Verb::Rename),
        "rm" => Ok(Verb::Rm),
        other => Err(format!("unknown node verb `{other}`")),
    }
}

fn json_object(args: &NodeArgs) -> String {
    let mut fields = vec![
        ("verb", Some(crate::json::string(verb_name(args.verb)))),
        ("name", args.name.as_deref().map(crate::json::string)),
        ("url", args.url.as_deref().map(crate::json::string)),
        ("ssh", args.ssh.as_deref().map(crate::json::string)),
        (
            "remoteJsrex",
            args.remote_jsrex.as_deref().map(crate::json::string),
        ),
        (
            "signingKey",
            args.signing_key.as_deref().map(crate::json::string),
        ),
        (
            "deployRoot",
            args.deploy_root.as_deref().map(crate::json::string),
        ),
        (
            "cloudRoot",
            args.cloud_root.as_deref().map(crate::json::string),
        ),
        ("v4", args.v4.as_deref().map(crate::json::string)),
        ("v6", args.v6.as_deref().map(crate::json::string)),
        ("meshV4", args.mesh_v4.as_deref().map(crate::json::string)),
        ("meshV6", args.mesh_v6.as_deref().map(crate::json::string)),
        ("rdns", args.rdns.as_deref().map(crate::json::string)),
    ];
    let operands: Vec<String> = args
        .operands
        .iter()
        .map(|value| crate::json::string(value))
        .collect();
    fields.push(("operands", Some(format!("[{}]", operands.join(", ")))));
    let aliases: Vec<String> = args
        .aliases
        .iter()
        .map(|value| crate::json::string(value))
        .collect();
    fields.push(("aliases", Some(format!("[{}]", aliases.join(", ")))));
    push_bool(&mut fields, "default", args.default);
    push_bool(&mut fields, "local", args.local);
    push_bool(&mut fields, "purge", args.purge);
    push_bool(&mut fields, "force", args.force);
    push_bool(&mut fields, "dynamic", args.dynamic);
    push_bool(&mut fields, "json", args.json);
    push_bool(&mut fields, "dryRun", args.dry_run);
    push_bool(&mut fields, "test", args.test);
    crate::json::object(&fields)
}

fn push_bool(fields: &mut Vec<(&'static str, Option<String>)>, name: &'static str, value: bool) {
    if value {
        fields.push((name, Some("true".to_string())));
    }
}

fn verb_name(verb: Verb) -> &'static str {
    match verb {
        Verb::Add => "add",
        Verb::List => "list",
        Verb::Show => "show",
        Verb::Use => "use",
        Verb::Test => "test",
        Verb::Sync => "sync",
        Verb::Apply => "apply",
        Verb::Rename => "rename",
        Verb::Rm => "rm",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn parsed(list: &[&str]) -> Result<NodeArgs, String> {
        parse(&args(list))
    }

    #[test]
    fn parses_node_verbs() {
        assert!(matches!(
            parsed(&["add", "node1", "--url", "https://hazel.example", "--ssh", "root@hazel.example", "--alias", "prod", "--alias", "cloud", "--default"]),
            Ok(a) if a.verb == Verb::Add && a.name.as_deref() == Some("node1") && a.aliases.len() == 2 && a.default
        ));
        assert!(
            matches!(parsed(&["list", "--json"]), Ok(a) if a.verb == Verb::List && a.name.is_none() && a.json)
        );
        assert!(
            matches!(parsed(&["show", "node1"]), Ok(a) if a.verb == Verb::Show && a.name.as_deref() == Some("node1"))
        );
        assert!(
            matches!(parsed(&["use", "node1", "--local"]), Ok(a) if a.verb == Verb::Use && a.local)
        );
        assert!(matches!(parsed(&["test", "node1"]), Ok(a) if a.verb == Verb::Test && a.test));
        assert!(
            matches!(parsed(&["sync", "node1", "--dry-run"]), Ok(a) if a.verb == Verb::Sync && a.dry_run)
        );
        assert!(
            matches!(parsed(&["apply", "node1", "--dry-run"]), Ok(a) if a.verb == Verb::Apply && a.dry_run)
        );
        assert!(
            matches!(parsed(&["rename", "old", "new"]), Ok(a) if a.verb == Verb::Rename && a.name.as_deref() == Some("old") && a.operands == ["new"])
        );
        assert!(
            matches!(parsed(&["rm", "node1", "--purge"]), Ok(a) if a.verb == Verb::Rm && a.purge)
        );
    }

    #[test]
    fn parses_node_address_flags() {
        assert!(matches!(
            parsed(&[
                "add", "node1", "--url", "https://hazel.example", "--v4", "203.0.113.10", "--v6", "2001:db8::1",
                "--mesh-v4", "100.64.0.1", "--mesh-v6", "fd7a:115c:a1e0::1", "--dynamic", "--rdns", "ns1.infra.example"
            ]),
            Ok(a) if a.v4.as_deref() == Some("203.0.113.10")
                && a.v6.as_deref() == Some("2001:db8::1")
                && a.mesh_v4.as_deref() == Some("100.64.0.1")
                && a.mesh_v6.as_deref() == Some("fd7a:115c:a1e0::1")
                && a.dynamic
                && a.rdns.as_deref() == Some("ns1.infra.example")
        ));
    }

    #[test]
    fn rejects_missing_url() {
        assert!(parsed(&["add", "node1"]).is_err());
    }

    #[test]
    fn rejects_unknown_flags() {
        assert!(parsed(&["list", "--nope"]).is_err());
    }

    #[test]
    fn rejects_too_many_operands() {
        assert!(parsed(&["list", "node1"]).is_err());
        assert!(parsed(&["show", "a", "b"]).is_err());
        assert!(parsed(&["add", "a", "b", "--url", "https://x.example"]).is_err());
        assert!(parsed(&["rename", "a", "b", "c"]).is_err());
    }
}
