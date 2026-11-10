//! Argument parsing and the JS bootstrap for `jsrex cloud`.
//!
//! The registry owns verb routing, flags and arity; this module maps the parsed
//! command into the cloud handler's typed options.

use std::path::Path;

#[cfg(test)]
use crate::registry::parse::parse as parse_args;
use crate::registry::parse::Parsed;

pub struct CloudArgs {
    pub verb: String,
    pub operand: Option<String>,
    pub operands: Vec<String>,
    pub to: Option<String>,
    pub node: Option<String>,
    pub graph: Option<String>,
    pub token: Option<String>,
    pub token_file: Option<String>,
    pub token_env: Option<String>,
    pub root: Option<String>,
    pub json: bool,
    pub revision: Option<u64>,
    pub file: Option<String>,
    pub ttl: Option<u64>,
    pub replace: bool,
    pub dry_run: bool,
    pub snapshot: bool,
    pub force: bool,
    pub dns: bool,
    pub certs: bool,
    pub gate: bool,
    pub gateway: bool,
    pub all: bool,
    pub no_publish: bool,
    pub only: Option<String>,
    pub bucket: Option<String>,
    pub projects: Option<String>,
    pub context: Option<String>,
}

#[cfg(test)]
pub fn parse(args: &[String]) -> Result<CloudArgs, String> {
    let mut argv = vec!["cloud".to_string()];
    argv.extend_from_slice(args);
    let parsed = parse_args(&argv).map_err(|error| error.to_string())?;
    from_parsed(parsed)
}

pub fn from_parsed(parsed: Parsed) -> Result<CloudArgs, String> {
    let path = parsed.command.path;
    let verb = path[1].to_string();
    let positionals: Vec<String> = parsed
        .positionals
        .iter()
        .map(|value| value.to_string())
        .collect();
    let operands = if verb == "dns" {
        let mut operands = vec![path[2].to_string()];
        operands.extend(positionals.iter().cloned());
        operands
    } else {
        positionals.clone()
    };
    let context = crate::context::Resolver::from_env().resolve(&parsed).ok();
    let context_json = context.as_ref().map(|context| context.to_json());
    let args = CloudArgs {
        verb,
        operand: positionals.first().cloned(),
        operands,
        to: parsed.value("to").map(str::to_string),
        node: parsed
            .value("node")
            .map(str::to_string)
            .or_else(|| context_node(&context)),
        graph: parsed.value("graph").map(str::to_string),
        token: parsed.value("token").map(str::to_string),
        token_file: parsed.value("token-file").map(str::to_string),
        token_env: parsed.value("token-env").map(str::to_string),
        root: parsed.value("root").map(str::to_string),
        json: parsed.boolean("json"),
        revision: number(parsed.value("revision"), "revision")?,
        file: parsed.value("file").map(str::to_string),
        ttl: number(parsed.value("ttl"), "ttl")?,
        replace: parsed.boolean("replace"),
        dry_run: parsed.boolean("dry-run"),
        snapshot: parsed.boolean("snapshot"),
        force: parsed.boolean("force"),
        dns: parsed.boolean("dns"),
        certs: parsed.boolean("certs"),
        gate: parsed.boolean("gate"),
        gateway: parsed.boolean("gateway"),
        all: parsed.boolean("all"),
        no_publish: parsed.boolean("no-publish"),
        only: parsed.value("only").map(str::to_string),
        bucket: parsed.value("bucket").map(str::to_string),
        projects: parsed
            .value("projects")
            .map(str::to_string)
            .or_else(|| project_projects(&context)),
        context: context_json,
    };
    if args.to.is_some() && args.node.is_none() && !has_auth(&args) {
        return Err(
            "cloud needs `--token`, `--token-file`, or `--token-env` (or `--node`)".to_string(),
        );
    }
    Ok(args)
}

pub fn module(root: &Path, args: &CloudArgs) -> Result<String, String> {
    crate::client::module(
        root,
        &["cli", "cloud.js"],
        "__jsrexCloud",
        &json_object(args),
    )
}

fn number(value: Option<&str>, name: &str) -> Result<Option<u64>, String> {
    match value {
        Some(value) => value
            .parse()
            .map(Some)
            .map_err(|_| format!("`--{name}` needs a non-negative integer, got `{value}`")),
        None => Ok(None),
    }
}

fn has_auth(args: &CloudArgs) -> bool {
    args.token.is_some() || args.token_file.is_some() || args.token_env.is_some()
}

fn context_node(context: &Option<crate::context::Context>) -> Option<String> {
    context
        .as_ref()
        .and_then(|context| context.node.as_ref())
        .and_then(|node| node.name.clone())
}

fn project_projects(context: &Option<crate::context::Context>) -> Option<String> {
    context
        .as_ref()
        .and_then(|context| context.app.as_ref())
        .and_then(|app| app.projects.clone())
}

fn json_object(args: &CloudArgs) -> String {
    let mut fields = vec![
        ("verb", Some(crate::json::string(&args.verb))),
        ("operand", args.operand.as_deref().map(crate::json::string)),
        ("to", args.to.as_deref().map(crate::json::string)),
        ("node", args.node.as_deref().map(crate::json::string)),
        ("graph", args.graph.as_deref().map(crate::json::string)),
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
        ("file", args.file.as_deref().map(crate::json::string)),
        ("operands", Some(crate::json::array(&args.operands))),
    ];
    if let Some(revision) = args.revision {
        fields.push(("revision", Some(revision.to_string())));
    }
    if let Some(ttl) = args.ttl {
        fields.push(("ttl", Some(ttl.to_string())));
    }
    push_bool(&mut fields, "json", args.json);
    push_bool(&mut fields, "replace", args.replace);
    push_bool(&mut fields, "dryRun", args.dry_run);
    push_bool(&mut fields, "snapshot", args.snapshot);
    push_bool(&mut fields, "force", args.force);
    push_bool(&mut fields, "dns", args.dns);
    push_bool(&mut fields, "certs", args.certs);
    push_bool(&mut fields, "gate", args.gate);
    push_bool(&mut fields, "gateway", args.gateway);
    push_bool(&mut fields, "all", args.all);
    push_bool(&mut fields, "noPublish", args.no_publish);
    fields.push(("only", args.only.as_deref().map(crate::json::string)));
    fields.push((
        "projects",
        args.projects.as_deref().map(crate::json::string),
    ));
    fields.push(("bucket", args.bucket.as_deref().map(crate::json::string)));
    fields.push(("context", args.context.clone()));
    crate::json::object(&fields)
}

fn push_bool(fields: &mut Vec<(&str, Option<String>)>, name: &'static str, value: bool) {
    if value {
        fields.push((name, Some("true".to_string())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn parsed(list: &[&str]) -> Result<CloudArgs, String> {
        parse(&args(list))
    }

    #[test]
    fn parses_cloud_verbs() {
        assert!(
            matches!(parsed(&["show", "--to", "u", "--token", "t"]), Ok(a) if a.verb == "show" && a.operand.is_none())
        );
        assert!(
            matches!(parsed(&["show", "app/auth", "--to", "u", "--token", "t"]), Ok(a) if a.operand.as_deref() == Some("app/auth"))
        );
        assert!(
            matches!(parsed(&["get", "app/auth", "--to", "u", "--token", "t"]), Ok(a) if a.operand.as_deref() == Some("app/auth"))
        );
        assert!(
            matches!(parsed(&["put", "app/auth", "--file", "a.json", "--to", "u", "--token", "t"]), Ok(a) if a.file.as_deref() == Some("a.json"))
        );
        assert!(
            matches!(parsed(&["rm", "app/auth", "--to", "u", "--token", "t"]), Ok(a) if a.verb == "rm")
        );
        assert!(
            matches!(parsed(&["export", "--to", "u", "--token", "t"]), Ok(a) if a.operand.is_none())
        );
        assert!(
            matches!(parsed(&["import", "cloud.json", "--replace", "--to", "u", "--token", "t"]), Ok(a) if a.replace && a.operand.as_deref() == Some("cloud.json"))
        );
        assert!(
            matches!(parsed(&["hosts", "--to", "u", "--token", "t"]), Ok(a) if a.verb == "hosts")
        );
        assert!(
            matches!(parsed(&["status", "--to", "u", "--token", "t", "--revision", "4", "--json"]), Ok(a) if a.revision == Some(4) && a.json)
        );
        assert!(
            matches!(parsed(&["apply", "--dns", "--certs", "--dry-run", "--to", "u", "--token", "t"]), Ok(a) if a.dns && a.certs && a.dry_run)
        );
        assert!(
            matches!(parsed(&["apply", "--all", "--force", "--to", "u", "--token", "t"]), Ok(a) if a.all && a.force)
        );
        assert!(
            matches!(parsed(&["explain", "union.hazel.example", "--to", "u", "--token", "t"]), Ok(a) if a.operand.as_deref() == Some("union.hazel.example"))
        );
        assert!(
            matches!(parsed(&["impact", "app/union", "--to", "u", "--token", "t"]), Ok(a) if a.operand.as_deref() == Some("app/union"))
        );
        assert!(
            matches!(parsed(&["deploy", "--only", "auth,union", "--projects", "p", "--to", "u", "--token", "t"]), Ok(a) if a.verb == "deploy" && a.only.as_deref() == Some("auth,union") && a.projects.as_deref() == Some("p"))
        );
        assert!(
            matches!(parsed(&["deploy", "--node", "echo", "--graph", "https://hazel.example", "--dry-run"]), Ok(a) if a.node.as_deref() == Some("echo") && a.graph.as_deref() == Some("https://hazel.example") && a.dry_run)
        );
    }

    #[test]
    fn parses_dns_record_commands() {
        let added = parsed(&[
            "dns",
            "add",
            "hazel.example",
            "foo.hazel.example",
            "A",
            "192.0.2.1",
            "--ttl",
            "300",
            "--to",
            "u",
            "--token",
            "t",
        ]);
        assert!(
            matches!(&added, Ok(a) if a.operands.len() == 5 && a.operands[0] == "add" && a.ttl == Some(300))
        );
        let removed = parsed(&[
            "dns",
            "rm",
            "hazel.example",
            "foo.hazel.example",
            "A",
            "--to",
            "u",
            "--token",
            "t",
        ]);
        assert!(matches!(&removed, Ok(a) if a.operands.len() == 4 && a.operands[0] == "rm"));
        assert!(parsed(&["dns", "add", "hazel.example", "--to", "u", "--token", "t"]).is_err());
        assert!(parsed(&["dns", "bogus", "hazel.example", "--to", "u", "--token", "t"]).is_err());
    }

    #[test]
    fn accepts_a_config_default() {
        assert!(parsed(&["show", "--token", "t"]).is_ok());
    }

    #[test]
    fn accepts_a_node_instead_of_to_and_token() {
        assert!(
            matches!(parsed(&["show", "--node", "node1"]), Ok(a) if a.node.as_deref() == Some("node1") && a.to.is_none())
        );
        assert!(
            matches!(parsed(&["show", "--node", "node1", "--token", "t"]), Ok(a) if a.node.as_deref() == Some("node1"))
        );
        assert!(
            matches!(parsed(&["show", "--node", "node1", "--to", "u"]), Ok(a) if a.node.as_deref() == Some("node1") && a.to.as_deref() == Some("u"))
        );
    }

    #[test]
    fn rejects_missing_auth_for_a_direct_endpoint() {
        assert!(parsed(&["show", "--to", "u"]).is_err());
        assert!(parsed(&["show"]).is_ok());
    }

    #[test]
    fn rejects_unknown_flags() {
        assert!(parsed(&["show", "--to", "u", "--token", "t", "--nope", "x"]).is_err());
    }

    #[test]
    fn rejects_put_without_file() {
        assert!(parsed(&["put", "app/auth", "--to", "u", "--token", "t"]).is_err());
    }

    #[test]
    fn rejects_unknown_verbs_and_bad_counts() {
        assert!(parsed(&["frobnicate", "--to", "u", "--token", "t"]).is_err());
        assert!(parsed(&["get", "--to", "u", "--token", "t"]).is_err());
        assert!(parsed(&["hosts", "extra", "--to", "u", "--token", "t"]).is_err());
        assert!(parsed(&["apply", "extra", "--to", "u", "--token", "t"]).is_err());
        assert!(parsed(&["deploy", "extra", "--to", "u", "--token", "t"]).is_err());
        assert!(matches!(
            parsed(&["explain", "--bucket", "releases", "--to", "u", "--token", "t"]),
            Ok(a) if a.bucket.as_deref() == Some("releases")
        ));
    }
}
