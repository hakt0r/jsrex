//! Deploy commands. `--list` and `--remove` remain flag modes of `deploy`;
//! `keygen` and `token` are the offline key tooling.

use super::types::{
    cmd, completes, conflicts, defaults, dir_flag, duration, example, file_flag, flag, opt,
    required, secret, valued, Auth, Command, Complete, Handler, Kind, NODE_CONTEXT,
};

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["deploy"],
        "push a bundle, list hosts, or remove one",
        "jsrex deploy [dir] --host HOST [--node NAME]",
        Handler::DeployPush,
        positionals = &[opt(
            "dir",
            "the bundle directory",
            Kind::Dir,
            Complete::Dirs
        )],
        flag_groups = &["transport"],
        flags = &[
            completes(
                valued("host", "HOST", "the app host (required when pushing)"),
                Complete::Hosts
            ),
            file_flag("entry", "FILE", "entry module (default index.js)"),
            conflicts(
                flag("list", "list the hosts this token may see"),
                &["remove"]
            ),
            conflicts(
                completes(
                    valued("remove", "HOST", "remove a host from the node"),
                    Complete::Hosts,
                ),
                &["list"],
            ),
        ],
        examples = &[
            example(
                "jsrex deploy ./site --host site.example --node node1",
                "push one app"
            ),
            example("jsrex deploy --list --node node1", "show deployed hosts"),
            example("jsrex deploy --remove site.example --node node1", "undeploy"),
        ],
        context = NODE_CONTEXT,
        auth = Some(Auth {
            operation: "deploy",
            scopes: &[],
        }),
        mutates = true,
    ),
    cmd!(
        &["deploy", "engine"],
        "roll the engine out across the cloud graph",
        "jsrex deploy engine (--all|--tag TAG|--node NAME[,NAME]) [--ref REF] [--dry-run] [--force] [--health]",
        Handler::DeployEngine,
        flag_groups = &["output"],
        flags = &[
            flag("all", "every node in the cloud graph"),
            valued("tag", "TAG", "select cloud nodes by tag"),
            valued("node", "NAME[,NAME]", "select cloud nodes by name"),
            valued(
                "from",
                "NAME",
                "cloud source node whose /_cloud/graph is read",
            ),
            valued("graph", "URL", "explicit cloud graph base URL"),
            valued("to", "URL", "talk to an explicit endpoint"),
            secret(valued("token", "TOKEN", "bearer token (visible in ps)")),
            valued("token-file", "FILE", "read the token from a file"),
            valued(
                "token-env",
                "VAR",
                "read the token from an environment variable",
            ),
            valued("root", "PATH", "endpoint mount path"),
            valued("ref", "REF", "git ref to build (default HEAD)"),
            flag("dry-run", "print the change without writing"),
            flag("force", "skip the safety check"),
            flag("health", "wait for the nodes to report healthy"),
        ],
        examples = &[
            example(
                "jsrex deploy engine --all --ref main",
                "roll every node from main",
            ),
            example(
                "jsrex deploy engine --tag @pr --dry-run",
                "preview a tag roll",
            ),
        ],
        mutates = true,
    ),
    cmd!(
        &["deploy", "keygen"],
        "generate an Ed25519 deploy key pair",
        "jsrex deploy keygen [--out DIR]",
        Handler::DeployKeygen,
        flags = &[dir_flag("out", "DIR", "output directory (default .)")],
        examples = &[example(
            "jsrex deploy keygen --out ./keys",
            "write the private and public JWK"
        )],
        mutates = true,
    ),
    cmd!(
        &["deploy", "token"],
        "sign a scoped deploy token offline",
        "jsrex deploy token --key FILE --scope HOST[,HOST]|* [--ttl SECONDS]",
        Handler::DeployToken,
        flags = &[
            required(file_flag("key", "FILE", "the private JWK")),
            required(valued("scope", "SCOPE", "host scope: *, exact or *.suffix")),
            duration(defaults(valued("ttl", "SECONDS", "token lifetime"), "900")),
            valued("issuer", "ISS", "override the issuer"),
            valued("audience", "AUD", "set the audience"),
        ],
        examples = &[example(
            "jsrex deploy token --key ./keys/deploy-key.json --scope site.example --ttl 900",
            "print a token for a script",
        )],
    ),
];
