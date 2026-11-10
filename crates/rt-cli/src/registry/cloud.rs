//! Cloud graph commands: inspect, edit intent, derive and apply.

use super::types::{
    cmd, completes, conflicts, dir_flag, duration, example, file_flag, flag, number, opt, req,
    required, valued, Auth, Command, Complete, Handler, Kind, CLOUD_CONTEXT,
};

const READ: Auth = Auth {
    operation: "cloud",
    scopes: &["cloud:read"],
};

const WRITE: Auth = Auth {
    operation: "cloud",
    scopes: &["cloud:write"],
};

const DNS: Auth = Auth {
    operation: "dns",
    scopes: &["dns:write"],
};

const APPLY: Auth = Auth {
    operation: "cloud",
    scopes: &[
        "cloud:write",
        "dns:write",
        "certs:write",
        "gate:write",
        "gateway:write",
    ],
};

const DEPLOY: Auth = Auth {
    operation: "deploy",
    scopes: &[],
};

const DNS_TYPES: &[&str] = &["A", "AAAA", "CNAME", "MX", "TXT", "NS", "SRV", "PTR"];

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["cloud", "show"],
        "show records, hosts or one selector",
        "jsrex cloud show [selector] [--json]",
        Handler::CloudShow,
        positionals = &[opt(
            "selector",
            "kind, kind/name, @tag or host",
            Kind::Selector,
            Complete::Kinds,
        )],
        flag_groups = &["output", "transport"],
        examples = &[
            example("jsrex cloud show", "every record"),
            example("jsrex cloud show app/auth", "one record"),
            example("jsrex cloud show @pr", "records carrying a tag"),
        ],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "get"],
        "show one record",
        "jsrex cloud get <kind>/<name> [--json]",
        Handler::CloudGet,
        positionals = &[req("record", "kind/name", Kind::KindName, Complete::Kinds)],
        flag_groups = &["output", "transport"],
        examples = &[example("jsrex cloud get app/auth", "one record")],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "put"],
        "write a record from a spec file",
        "jsrex cloud put <kind>/<name> --file FILE [--revision N] [--dry-run]",
        Handler::CloudPut,
        positionals = &[req("record", "kind/name", Kind::KindName, Complete::Kinds)],
        flag_groups = &["output", "transport", "dry"],
        flags = &[
            required(file_flag("file", "FILE", "the spec file, or - for stdin")),
            number(valued(
                "revision",
                "N",
                "reject the write unless it is this revision",
            )),
        ],
        examples = &[
            example(
                "jsrex cloud put app/auth --file app.json",
                "replace an app spec"
            ),
            example(
                "jsrex cloud put zone/hazel.example --file -",
                "read the spec from stdin"
            ),
        ],
        context = CLOUD_CONTEXT,
        auth = Some(WRITE),
        mutates = true,
    ),
    cmd!(
        &["cloud", "rm"],
        "delete a record",
        "jsrex cloud rm <kind>/<name> [--revision N] [--dry-run]",
        Handler::CloudRm,
        positionals = &[req("record", "kind/name", Kind::KindName, Complete::Kinds)],
        flag_groups = &["output", "transport", "dry"],
        flags = &[number(valued(
            "revision",
            "N",
            "reject the write unless it is this revision",
        ))],
        examples = &[example("jsrex cloud rm app/old-thing", "delete a record")],
        context = CLOUD_CONTEXT,
        auth = Some(WRITE),
        mutates = true,
    ),
    cmd!(
        &["cloud", "export"],
        "print or write the portable graph",
        "jsrex cloud export [file] [--snapshot]",
        Handler::CloudExport,
        positionals = &[opt("file", "the output file", Kind::File, Complete::Files)],
        flag_groups = &["output", "transport"],
        flags = &[flag("snapshot", "include a snapshot")],
        examples = &[
            example("jsrex cloud export", "print the graph"),
            example("jsrex cloud export backup.json", "write a backup"),
        ],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "import"],
        "load a portable graph",
        "jsrex cloud import <file> [--replace] [--dry-run]",
        Handler::CloudImport,
        positionals = &[req("file", "the graph file", Kind::File, Complete::Files)],
        flag_groups = &["output", "transport", "dry"],
        flags = &[flag("replace", "delete records absent from the file")],
        examples = &[example(
            "jsrex cloud import cloud.json --replace",
            "replace the graph"
        )],
        context = CLOUD_CONTEXT,
        auth = Some(WRITE),
        mutates = true,
    ),
    cmd!(
        &["cloud", "hosts"],
        "list the derived host view",
        "jsrex cloud hosts [--json]",
        Handler::CloudHosts,
        flag_groups = &["output", "transport"],
        examples = &[example("jsrex cloud hosts", "host, app and scope")],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "plan"],
        "print the derived artifacts",
        "jsrex cloud plan [--json]",
        Handler::CloudPlan,
        flag_groups = &["output", "transport"],
        examples = &[example(
            "jsrex cloud plan",
            "routes, DNS, certs and gateway"
        )],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "status"],
        "compare desired state with live state",
        "jsrex cloud status [--revision N] [--json]",
        Handler::CloudStatus,
        flag_groups = &["output", "transport"],
        flags = &[number(valued(
            "revision",
            "N",
            "compare against this revision",
        ))],
        examples = &[example("jsrex cloud status", "drift report")],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "apply"],
        "reconcile derived artifacts",
        "jsrex cloud apply [--dns|--certs|--gate|--gateway|--all] [--dry-run]",
        Handler::CloudApply,
        flag_groups = &["output", "transport", "dry", "force"],
        flags = &[
            flag("dns", "apply DNS"),
            flag("certs", "apply certificates"),
            flag("gate", "apply the gate registry"),
            flag("gateway", "apply the gateway table"),
            conflicts(
                flag("all", "apply every step"),
                &["dns", "certs", "gate", "gateway"],
            ),
        ],
        examples = &[
            example(
                "jsrex cloud apply --all --dry-run",
                "validate and print the change"
            ),
            example("jsrex cloud apply --dns --certs", "apply two steps"),
        ],
        context = CLOUD_CONTEXT,
        auth = Some(APPLY),
        mutates = true,
    ),
    cmd!(
        &["cloud", "explain"],
        "explain one host or bucket end to end",
        "jsrex cloud explain [<host>] [--bucket <name>] [--json]",
        Handler::CloudExplain,
        positionals = &[opt("host", "the hostname", Kind::Host, Complete::Hosts)],
        flags = &[valued(
            "bucket",
            "NAME",
            "explain a bucket instead of a host"
        )],
        flag_groups = &["output", "transport"],
        examples = &[
            example(
                "jsrex cloud explain union.hazel.example",
                "route, DNS, cert, gate"
            ),
            example(
                "jsrex cloud explain --bucket releases",
                "bucket row, source and cache hosts"
            ),
        ],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "impact"],
        "show the derived diff a change would cause",
        "jsrex cloud impact <kind>/<name> [--json]",
        Handler::CloudImpact,
        positionals = &[req("record", "kind/name", Kind::KindName, Complete::Kinds)],
        flag_groups = &["output", "transport"],
        examples = &[example(
            "jsrex cloud impact app/union",
            "what a record change touches"
        )],
        context = CLOUD_CONTEXT,
        auth = Some(READ),
    ),
    cmd!(
        &["cloud", "dns", "add"],
        "add a DNS record to a zone",
        "jsrex cloud dns add <zone> <owner> <type> <value> [--ttl N]",
        Handler::CloudDnsAdd,
        positionals = &[
            req("zone", "the zone apex", Kind::Zone, Complete::Kinds),
            req("owner", "the record owner", Kind::Text, Complete::None),
            req(
                "type",
                "A, AAAA, CNAME, MX, TXT, NS, SRV or PTR",
                Kind::RecordType,
                Complete::Static(DNS_TYPES),
            ),
            req("value", "the record value", Kind::Value, Complete::None),
        ],
        flag_groups = &["output", "transport"],
        flags = &[duration(valued("ttl", "N", "record TTL in seconds"))],
        examples = &[example(
            "jsrex cloud dns add hazel.example _imap._tcp.hazel.example SRV '0 1 993 mail.hazel.example' --ttl 43200",
            "add a service record",
        )],
        context = CLOUD_CONTEXT,
        auth = Some(DNS),
        mutates = true,
    ),
    cmd!(
        &["cloud", "dns", "rm"],
        "remove a DNS record from a zone",
        "jsrex cloud dns rm <zone> <owner> <type>",
        Handler::CloudDnsRm,
        positionals = &[
            req("zone", "the zone apex", Kind::Zone, Complete::Kinds),
            req("owner", "the record owner", Kind::Text, Complete::None),
            req(
                "type",
                "the record type",
                Kind::RecordType,
                Complete::Static(DNS_TYPES),
            ),
        ],
        flag_groups = &["output", "transport"],
        examples = &[example(
            "jsrex cloud dns rm hazel.example old.hazel.example A",
            "remove a record"
        )],
        context = CLOUD_CONTEXT,
        auth = Some(DNS),
        mutates = true,
    ),
    cmd!(
        &["cloud", "deploy"],
        "deploy every app in the graph",
        "jsrex cloud deploy [--only APP[,APP]] [--projects DIR] [--dry-run]",
        Handler::CloudDeploy,
        flag_groups = &["output", "transport", "dry"],
        flags = &[
            completes(
                valued("only", "APP[,APP]", "deploy only these apps"),
                Complete::Apps
            ),
            dir_flag("projects", "DIR", "local project directories"),
            valued("graph", "URL", "read the plan from another node"),
        ],
        examples = &[
            example("jsrex cloud deploy --node node1", "deploy every app"),
            example(
                "jsrex cloud deploy --only auth,union --dry-run",
                "one dry run"
            ),
        ],
        context = CLOUD_CONTEXT,
        auth = Some(DEPLOY),
        mutates = true,
    ),
];
