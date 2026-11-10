//! `jsrex deploy engine`: build the runtime once per arch and roll it across
//! the cloud nodes selected by the JS orchestrator.

use super::{has_auth, DeployArgs, Mode};
use crate::registry::parse::Parsed;

pub(super) fn from_parsed(parsed: &Parsed) -> Result<DeployArgs, String> {
    let args = DeployArgs {
        mode: Mode::Engine,
        all: parsed.boolean("all"),
        tag: parsed.value("tag").map(str::to_string),
        node: parsed.value("node").map(str::to_string),
        from: parsed.value("from").map(str::to_string),
        graph: parsed.value("graph").map(str::to_string),
        git_ref: parsed.value("ref").map(str::to_string),
        to: parsed.value("to").map(str::to_string),
        token: parsed.value("token").map(str::to_string),
        token_file: parsed.value("token-file").map(str::to_string),
        token_env: parsed.value("token-env").map(str::to_string),
        root: parsed.value("root").map(str::to_string),
        dry_run: parsed.boolean("dry-run"),
        force: parsed.boolean("force"),
        health: parsed.boolean("health"),
        json: parsed.boolean("json"),
        ..DeployArgs::default()
    };
    validate(&args)?;
    Ok(args)
}

pub(super) fn json(args: &DeployArgs) -> String {
    let field = |value: Option<&str>| {
        Some(
            value
                .map(crate::json::string)
                .unwrap_or_else(|| "null".to_string()),
        )
    };
    let fields = [
        ("mode", Some(crate::json::string("engine"))),
        ("all", Some(bool_json(args.all))),
        ("tag", field(args.tag.as_deref())),
        ("node", field(args.node.as_deref())),
        ("from", field(args.from.as_deref())),
        ("ref", field(args.git_ref.as_deref())),
        ("graph", field(args.graph.as_deref())),
        ("to", field(args.to.as_deref())),
        ("token", field(args.token.as_deref())),
        ("tokenFile", field(args.token_file.as_deref())),
        ("tokenEnv", field(args.token_env.as_deref())),
        ("root", field(args.root.as_deref())),
        ("dryRun", Some(bool_json(args.dry_run))),
        ("force", Some(bool_json(args.force))),
        ("health", Some(bool_json(args.health))),
        ("json", Some(bool_json(args.json))),
    ];
    crate::json::object(&fields)
}

fn validate(args: &DeployArgs) -> Result<(), String> {
    if !args.all && args.tag.is_none() && args.node.is_none() {
        return Err(needs("`--all`, `--tag`, or `--node`"));
    }
    if args.to.is_some() && !has_auth(args) {
        return Err(needs(
            "`--token`, `--token-file`, or `--token-env` with `--to`",
        ));
    }
    Ok(())
}

fn needs(what: &str) -> String {
    format!("deploy engine needs {what}\n\n`jsrex help deploy engine`")
}

fn bool_json(value: bool) -> String {
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    fn command(list: &[&str]) -> Result<DeployArgs, String> {
        parse(&args(list))
    }

    #[test]
    fn parses_engine_rollout() {
        assert!(
            matches!(command(&["engine", "--all", "--ref", "main", "--dry-run", "--force", "--health"]), Ok(a) if a.mode == Mode::Engine && a.all && a.git_ref.as_deref() == Some("main") && a.dry_run && a.force && a.health)
        );
        assert!(
            matches!(command(&["engine", "--tag", "@pr"]), Ok(a) if a.mode == Mode::Engine && a.tag.as_deref() == Some("@pr") && !a.all)
        );
        assert!(
            matches!(command(&["engine", "--node", "node1,union"]), Ok(a) if a.node.as_deref() == Some("node1,union"))
        );
        assert!(command(&["engine"]).is_err());
        assert!(command(&["engine", "--all", "--to", "u"]).is_err());
        assert!(
            matches!(command(&["engine", "--all", "--to", "u", "--token", "t"]), Ok(a) if a.to.as_deref() == Some("u"))
        );
    }

    #[test]
    fn engine_json_has_only_the_bootstrap_keys() {
        let parsed = command(&["engine", "--all", "--graph", "https://g", "--json"]).unwrap();
        let document = json(&parsed);
        let keys = "mode all tag node from ref graph to token tokenFile tokenEnv root dryRun force health json";
        for key in keys.split(' ') {
            assert!(document.contains(&format!("\"{key}\":")), "missing {key}");
        }
        assert!(document.contains("\"mode\": \"engine\""));
        assert!(document.contains("\"all\": true"));
        assert!(document.contains("\"tag\": null"));
        assert!(document.contains("\"dryRun\": false"));
        assert!(!document.contains("\"dir\":"));
        assert!(!document.contains("\"host\":"));
        assert!(!document.contains("\"entry\":"));
    }
}
