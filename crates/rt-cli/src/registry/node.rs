//! Node inventory commands: register, select, test and sync.

use super::types::{
    cmd, dir_flag, example, file_flag, flag, repeat, req, required, valued, Auth, Command,
    Complete, Handler, Kind, NODE_CONTEXT,
};

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["node", "add"],
        "register a node",
        "jsrex node add <name> --url URL [--ssh user@host] [--signing-key PATH] [--v4 IP] [--v6 IP] [--mesh-v4 IP] [--mesh-v6 IP] [--dynamic] [--rdns NAME] [--default]",
        Handler::NodeAdd,
        positionals = &[req(
            "name",
            "the local node name",
            Kind::Text,
            Complete::None
        )],
        flag_groups = &["output"],
        flags = &[
            required(valued("url", "URL", "the node base URL")),
            valued(
                "ssh",
                "USER@HOST",
                "used only for remote minting and diagnostics"
            ),
            valued("remote-jsrex", "PATH", "remote binary path"),
            file_flag("signing-key", "PATH", "remote private JWK path"),
            dir_flag("deploy-root", "PATH", "deploy mount"),
            dir_flag("cloud-root", "PATH", "cloud mount"),
            valued("v4", "IP", "public IPv4 address"),
            valued("v6", "IP", "public IPv6 address"),
            valued("mesh-v4", "IP", "private mesh IPv4 address"),
            valued("mesh-v6", "IP", "private mesh IPv6 address"),
            flag("dynamic", "the public address is maintained by dyndns"),
            valued("rdns", "NAME", "reverse DNS name"),
            repeat(valued("alias", "NAME", "an alternative node name")),
            flag("default", "make this the default node"),
            flag("force", "overwrite an existing node"),
        ],
        examples = &[example(
            "jsrex node add node1 --url https://hazel.example --ssh root@hazel.example --default",
            "register a production node",
        )],
        mutates = true,
    ),
    cmd!(
        &["node", "list"],
        "list configured nodes",
        "jsrex node list [--json]",
        Handler::NodeList,
        flag_groups = &["output"],
        examples = &[example("jsrex node list", "nodes, tokens and expiry")],
    ),
    cmd!(
        &["node", "show"],
        "show one node",
        "jsrex node show <name> [--json]",
        Handler::NodeShow,
        positionals = &[req(
            "name",
            "the node name or alias",
            Kind::Node,
            Complete::Nodes
        )],
        flag_groups = &["output"],
        examples = &[example("jsrex node show node1", "url, tags and token state")],
    ),
    cmd!(
        &["node", "use"],
        "select the default node",
        "jsrex node use <name> [--local]",
        Handler::NodeUse,
        positionals = &[req(
            "name",
            "the node name or alias",
            Kind::Node,
            Complete::Nodes
        )],
        flags = &[flag("local", "write the project .jsrex.json instead")],
        examples = &[
            example("jsrex node use node1", "set the global default"),
            example("jsrex node use node1 --local", "pin this repository"),
        ],
        mutates = true,
    ),
    cmd!(
        &["node", "test"],
        "check health and auth",
        "jsrex node test <name> [--json]",
        Handler::NodeTest,
        positionals = &[req(
            "name",
            "the node name or alias",
            Kind::Node,
            Complete::Nodes
        )],
        flag_groups = &["output"],
        examples = &[example("jsrex node test node1", "GET /_health and the graph")],
        context = NODE_CONTEXT,
        auth = Some(Auth {
            operation: "cloud",
            scopes: &["cloud:read"],
        }),
    ),
    cmd!(
        &["node", "sync"],
        "pull node records from the cloud graph",
        "jsrex node sync <name> [--dry-run]",
        Handler::NodeSync,
        positionals = &[req(
            "name",
            "the node name or alias",
            Kind::Node,
            Complete::Nodes
        )],
        flag_groups = &["output", "dry"],
        examples = &[example(
            "jsrex node sync node1 --dry-run",
            "show the diff first"
        )],
        context = NODE_CONTEXT,
        auth = Some(Auth {
            operation: "cloud",
            scopes: &["cloud:read"],
        }),
        mutates = true,
    ),
    cmd!(
        &["node", "apply"],
        "push local node records to the cloud graph",
        "jsrex node apply <name> [--dry-run]",
        Handler::NodeApply,
        positionals = &[req(
            "name",
            "the node name or alias",
            Kind::Node,
            Complete::Nodes
        )],
        flag_groups = &["output", "dry"],
        examples = &[example(
            "jsrex node apply node1 --dry-run",
            "show the records first"
        )],
        context = NODE_CONTEXT,
        auth = Some(Auth {
            operation: "cloud",
            scopes: &["cloud:read", "cloud:write"],
        }),
        mutates = true,
    ),
    cmd!(
        &["node", "rename"],
        "rename a node and move its tokens",
        "jsrex node rename <old> <new>",
        Handler::NodeRename,
        positionals = &[
            req("old", "the current name", Kind::Node, Complete::Nodes),
            req("new", "the new name", Kind::Text, Complete::None),
        ],
        examples = &[example(
            "jsrex node rename node1 prod",
            "rename and migrate tokens"
        )],
        mutates = true,
    ),
    cmd!(
        &["node", "rm"],
        "remove a node",
        "jsrex node rm <name> [--purge] [--force]",
        Handler::NodeRm,
        positionals = &[req(
            "name",
            "the node name or alias",
            Kind::Node,
            Complete::Nodes
        )],
        flag_groups = &["output", "force"],
        flags = &[flag("purge", "also delete token material")],
        examples = &[example(
            "jsrex node rm node1 --purge",
            "forget a node and its tokens"
        )],
        mutates = true,
    ),
];
