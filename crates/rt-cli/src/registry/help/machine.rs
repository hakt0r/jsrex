//! `help --json`: the stable registry schema for editors and TUIs.

use super::super::{all, flags, version, REGISTRY};
use crate::registry::types::{Command, Complete, Flag, Handler, Kind, Positional};

pub(super) fn document() -> String {
    let commands: Vec<String> = all().map(command_json).collect();
    let topics: Vec<String> = REGISTRY
        .topics
        .iter()
        .map(|topic| {
            crate::json::object(&[
                ("name", Some(crate::json::string(topic.name))),
                ("title", Some(crate::json::string(topic.title))),
                ("body", Some(crate::json::string(topic.body))),
            ])
        })
        .collect();
    format!(
        "{{\n  \"version\": {},\n  \"commands\": [\n    {}\n  ],\n  \"topics\": [\n    {}\n  ]\n}}\n",
        version(),
        commands.join(",\n    "),
        topics.join(",\n    ")
    )
}

fn command_json(command: &Command) -> String {
    let path = string_array(command.path);
    let aliases: Vec<String> = command
        .aliases
        .iter()
        .map(|alias| string_array(alias))
        .collect();
    let positionals: Vec<String> = command.positionals.iter().map(positional_json).collect();
    let flags: Vec<String> = flags(command).iter().map(|flag| flag_json(flag)).collect();
    let examples: Vec<String> = command
        .examples
        .iter()
        .map(|example| {
            crate::json::object(&[
                ("command", Some(crate::json::string(example.command))),
                ("summary", Some(crate::json::string(example.summary))),
            ])
        })
        .collect();
    let context = crate::json::object(&[
        ("node", Some(bool_json(command.context.node))),
        ("app", Some(bool_json(command.context.app))),
        ("cloud", Some(bool_json(command.context.cloud))),
    ]);
    let auth = command.auth.as_ref().map(|auth| {
        crate::json::object(&[
            ("operation", Some(crate::json::string(auth.operation))),
            ("scopes", Some(string_array(auth.scopes))),
        ])
    });
    crate::json::object(&[
        ("path", Some(path)),
        ("aliases", Some(format!("[{}]", aliases.join(", ")))),
        ("summary", Some(crate::json::string(command.summary))),
        ("usage", Some(crate::json::string(command.usage))),
        ("positionals", Some(format!("[{}]", positionals.join(", ")))),
        (
            "flagGroups",
            Some(format!(
                "[{}]",
                command
                    .flag_groups
                    .iter()
                    .map(|group| crate::json::string(group))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        ),
        ("flags", Some(format!("[{}]", flags.join(", ")))),
        ("examples", Some(format!("[{}]", examples.join(", ")))),
        ("context", Some(context)),
        ("auth", auth),
        ("mutates", Some(bool_json(command.mutates))),
        ("hidden", Some(bool_json(command.hidden))),
        ("deprecated", command.deprecated.map(crate::json::string)),
        (
            "handler",
            Some(crate::json::string(handler_name(command.handler))),
        ),
    ])
}

fn positional_json(positional: &Positional) -> String {
    crate::json::object(&[
        ("name", Some(crate::json::string(positional.name))),
        ("summary", Some(crate::json::string(positional.summary))),
        (
            "kind",
            Some(crate::json::string(kind_name(positional.kind))),
        ),
        ("required", Some(bool_json(positional.required))),
        ("variadic", Some(bool_json(positional.variadic))),
        (
            "complete",
            Some(crate::json::string(complete_name(positional.complete))),
        ),
    ])
}

fn flag_json(flag: &Flag) -> String {
    crate::json::object(&[
        ("long", Some(crate::json::string(flag.long))),
        (
            "short",
            flag.short
                .map(|short| crate::json::string(&short.to_string())),
        ),
        ("value", flag.value.map(crate::json::string)),
        ("values", Some(string_array(flag.values))),
        ("summary", Some(crate::json::string(flag.summary))),
        ("default", flag.default.map(crate::json::string)),
        ("repeatable", Some(bool_json(flag.repeatable))),
        ("secret", Some(bool_json(flag.secret))),
        ("required", Some(bool_json(flag.required))),
        ("kind", Some(crate::json::string(kind_name(flag.kind)))),
        ("conflicts", Some(string_array(flag.conflicts))),
        ("requires", Some(string_array(flag.requires))),
        (
            "complete",
            Some(crate::json::string(complete_name(flag.complete))),
        ),
        ("hidden", Some(bool_json(flag.hidden))),
    ])
}

fn string_array(values: &[&str]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|value| crate::json::string(value))
        .collect();
    format!("[{}]", items.join(", "))
}

fn bool_json(value: bool) -> String {
    if value {
        "true".to_string()
    } else {
        "false".to_string()
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Node => "node",
        Kind::Host => "host",
        Kind::Dir => "dir",
        Kind::File => "file",
        Kind::Spec => "spec",
        Kind::Selector => "selector",
        Kind::KindName => "kindName",
        Kind::Zone => "zone",
        Kind::RecordType => "recordType",
        Kind::Scope => "scope",
        Kind::Text => "text",
        Kind::Value => "value",
        Kind::Code => "code",
        Kind::Number => "number",
        Kind::Duration => "duration",
    }
}

fn complete_name(complete: Complete) -> &'static str {
    match complete {
        Complete::None => "none",
        Complete::Static(_) => "static",
        Complete::Files => "files",
        Complete::Dirs => "dirs",
        Complete::Nodes => "nodes",
        Complete::Apps => "apps",
        Complete::Hosts => "hosts",
        Complete::Secrets => "secrets",
        Complete::Kinds => "kinds",
        Complete::Scopes => "scopes",
        Complete::Presets => "presets",
        Complete::Providers => "providers",
        Complete::Tasks => "tasks",
    }
}

fn handler_name(handler: Handler) -> &'static str {
    match handler {
        Handler::Repl => "repl",
        Handler::Run => "run",
        Handler::Task => "task",
        Handler::Eval => "eval",
        Handler::Mcp => "mcp",
        Handler::Serve => "serve",
        Handler::Compile => "compile",
        Handler::DeployPush => "deploy.push",
        Handler::DeployKeygen => "deploy.keygen",
        Handler::DeployToken => "deploy.token",
        Handler::DeployEngine => "deploy.engine",
        Handler::Login => "login",
        Handler::CloudShow => "cloud.show",
        Handler::CloudGet => "cloud.get",
        Handler::CloudPut => "cloud.put",
        Handler::CloudRm => "cloud.rm",
        Handler::CloudExport => "cloud.export",
        Handler::CloudImport => "cloud.import",
        Handler::CloudHosts => "cloud.hosts",
        Handler::CloudPlan => "cloud.plan",
        Handler::CloudStatus => "cloud.status",
        Handler::CloudApply => "cloud.apply",
        Handler::CloudExplain => "cloud.explain",
        Handler::CloudImpact => "cloud.impact",
        Handler::CloudDnsAdd => "cloud.dns.add",
        Handler::CloudDnsRm => "cloud.dns.rm",
        Handler::CloudDeploy => "cloud.deploy",
        Handler::NodeAdd => "node.add",
        Handler::NodeList => "node.list",
        Handler::NodeShow => "node.show",
        Handler::NodeUse => "node.use",
        Handler::NodeTest => "node.test",
        Handler::NodeSync => "node.sync",
        Handler::NodeApply => "node.apply",
        Handler::NodeRename => "node.rename",
        Handler::NodeRm => "node.rm",
        Handler::StoreLs => "store.ls",
        Handler::StoreBuckets => "store.buckets",
        Handler::StorePut => "store.put",
        Handler::StoreGet => "store.get",
        Handler::StoreStat => "store.stat",
        Handler::StoreRm => "store.rm",
        Handler::StoreUrl => "store.url",
        Handler::StoreTree => "store.tree",
        Handler::TokenMint => "token.mint",
        Handler::TokenList => "token.list",
        Handler::TokenRefresh => "token.refresh",
        Handler::TokenRm => "token.rm",
        Handler::TokenPath => "token.path",
        Handler::SecretsInfo => "secrets.info",
        Handler::SecretsList => "secrets.list",
        Handler::SecretsGet => "secrets.get",
        Handler::SecretsSet => "secrets.set",
        Handler::SecretsRemove => "secrets.remove",
        Handler::SecretsMigrate => "secrets.migrate",
        Handler::VendorAdd => "vendor.add",
        Handler::VendorRemove => "vendor.remove",
        Handler::ModuleList => "modules",
        Handler::ModuleUpgrade => "upgrade",
        Handler::DevBless => "dev.bless",
        Handler::DevCaps => "dev.caps",
        Handler::DevUnbless => "dev.unbless",
        Handler::Test => "test",
        Handler::ProbeHealth => "probe.health",
        Handler::ProbeStatus => "probe.status",
        Handler::ProbeAttach => "probe.attach",
        Handler::Help => "help",
        Handler::Complete => "complete",
        Handler::Version => "version",
    }
}
