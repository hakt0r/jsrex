//! The temporary probes: `health`, `status`, `attach`.
//!
//! Each command injects one probe, uses it, and revokes it. Nothing is left
//! mounted on the node; there is no standing health or status route.

use super::types::{
    cmd, completes, duration, example, flag, number, valued, Auth, Command, Complete, Handler,
    NODE_CONTEXT,
};

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["health"],
        "ask a node for one readiness verdict",
        "jsrex health [--node NAME] [--ttl MS]",
        Handler::ProbeHealth,
        flag_groups = &["transport", "output"],
        flags = &[duration(valued(
            "ttl",
            "MS",
            "probe lifetime in milliseconds (default 60000)"
        ))],
        examples = &[
            example(
                "jsrex health --node node1",
                "one verdict, then the route is gone"
            ),
            example(
                "jsrex health --to https://hazel.example --token-env TOKEN",
                "probe a node without a stored credential",
            ),
        ],
        context = NODE_CONTEXT,
        auth = Some(Auth {
            operation: "deploy",
            scopes: &[],
        }),
        mutates = true,
    ),
    cmd!(
        &["status"],
        "inject a temporary status probe",
        "jsrex status [--node NAME] [--watch] [--json]",
        Handler::ProbeStatus,
        flag_groups = &["transport", "output"],
        flags = &[
            duration(valued(
                "ttl",
                "MS",
                "probe lifetime in milliseconds (default 60000)"
            )),
            flag("watch", "poll the same probe until interrupted"),
        ],
        examples = &[
            example("jsrex status --node node1", "one snapshot of the live node"),
            example("jsrex status --watch", "poll in place"),
        ],
        context = NODE_CONTEXT,
        auth = Some(Auth {
            operation: "deploy",
            scopes: &[],
        }),
        mutates = true,
    ),
    cmd!(
        &["attach"],
        "attach DevTools to a live runtime",
        "jsrex attach [--app HOST] [--port N] [--node NAME]",
        Handler::ProbeAttach,
        aliases = &[&["debug"]],
        flag_groups = &["transport"],
        flags = &[
            completes(
                valued("app", "HOST", "attach to the worker serving this host"),
                Complete::Apps
            ),
            number(valued("port", "N", "local DevTools port (default 9229)")),
            duration(valued(
                "ttl",
                "MS",
                "probe lifetime in milliseconds (default 60000)"
            )),
        ],
        examples = &[
            example("jsrex attach --node node1", "debug the node runtime"),
            example(
                "jsrex attach --app site.example",
                "debug the worker that is serving the host",
            ),
        ],
        context = NODE_CONTEXT,
        auth = Some(Auth {
            operation: "deploy",
            scopes: &[],
        }),
        mutates = true,
    ),
];
