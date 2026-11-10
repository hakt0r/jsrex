//! Token commands: mint, inspect and remove node credentials.

use super::types::{
    cmd, completes, defaults, duration, enum_flag, example, opt, req, required, valued, Command,
    Complete, Handler, Kind, NODE_CONTEXT,
};

const DEFAULT_TTL: &str = "86400";
const PRESETS: &[&str] = &["deploy", "cloud", "ops", "read", "dns", "certs"];
const KINDS: &[&str] = &[
    "deploy", "cloud", "dns", "certs", "gate", "gateway", "ops", "read",
];

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["token", "mint"],
        "mint a token for a node over SSH",
        "jsrex token mint <node> (--preset NAME|--scope SCOPE) [--ttl SECONDS]",
        Handler::TokenMint,
        positionals = &[req("node", "the node name", Kind::Node, Complete::Nodes)],
        flag_groups = &["output"],
        flags = &[
            completes(
                enum_flag("preset", "NAME", PRESETS, "scope preset"),
                Complete::Presets
            ),
            completes(
                valued("scope", "SCOPE", "explicit comma-separated scopes"),
                Complete::Scopes
            ),
            valued("hosts", "HOST[,HOST]", "host scope for the deploy preset"),
            defaults(
                duration(valued("ttl", "SECONDS", "token lifetime")),
                DEFAULT_TTL
            ),
            enum_flag("kind", "KIND", KINDS, "token kind"),
        ],
        examples = &[
            example("jsrex token mint node1 --preset deploy", "a deploy token"),
            example(
                "jsrex token mint node1 --preset cloud --ttl 600",
                "a short cloud token"
            ),
        ],
        context = NODE_CONTEXT,
        mutates = true,
    ),
    cmd!(
        &["token", "list"],
        "list tokens and expiry",
        "jsrex token list [node] [--json]",
        Handler::TokenList,
        positionals = &[opt(
            "node",
            "limit to one node",
            Kind::Node,
            Complete::Nodes
        )],
        flag_groups = &["output"],
        examples = &[example(
            "jsrex token list",
            "scope, expiry and source, never values"
        )],
        context = NODE_CONTEXT,
    ),
    cmd!(
        &["token", "refresh"],
        "re-mint a stored token",
        "jsrex token refresh <node> --kind KIND [--ttl SECONDS]",
        Handler::TokenRefresh,
        positionals = &[req("node", "the node name", Kind::Node, Complete::Nodes)],
        flag_groups = &["output"],
        flags = &[
            required(enum_flag("kind", "KIND", KINDS, "token kind")),
            completes(
                valued("scope", "SCOPE", "override the stored scope"),
                Complete::Scopes
            ),
            defaults(
                duration(valued("ttl", "SECONDS", "token lifetime")),
                DEFAULT_TTL
            ),
        ],
        examples = &[example(
            "jsrex token refresh node1 --kind cloud --ttl 600",
            "re-mint"
        )],
        context = NODE_CONTEXT,
        mutates = true,
    ),
    cmd!(
        &["token", "rm"],
        "remove a stored token",
        "jsrex token rm <node> --kind KIND",
        Handler::TokenRm,
        positionals = &[req("node", "the node name", Kind::Node, Complete::Nodes)],
        flags = &[required(enum_flag("kind", "KIND", KINDS, "token kind"))],
        examples = &[example(
            "jsrex token rm node1 --kind deploy",
            "delete the token"
        )],
        context = NODE_CONTEXT,
        mutates = true,
    ),
    cmd!(
        &["token", "path"],
        "print where a token is stored",
        "jsrex token path <node> --kind KIND",
        Handler::TokenPath,
        positionals = &[req("node", "the node name", Kind::Node, Complete::Nodes)],
        flags = &[required(enum_flag("kind", "KIND", KINDS, "token kind"))],
        examples = &[example(
            "jsrex token path node1 --kind cloud",
            "the secrets-store file"
        )],
        context = NODE_CONTEXT,
    ),
];
