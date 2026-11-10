//! Shared flag groups. Commands reference these by name so `--json`,
//! `--node` and `--dry-run` are declared once.

use super::types::{flag, node_flag, secret, valued, Flag};

pub static OUTPUT: &[Flag] = &[
    flag("json", "machine-readable output"),
    flag("quiet", "suppress human output"),
    flag("verbose", "show causes and extra detail"),
    flag("no-color", "disable ANSI colour"),
];

pub static TRANSPORT: &[Flag] = &[
    node_flag("node", "NAME", "use a configured node"),
    valued("to", "URL", "talk to an explicit endpoint"),
    secret(valued("token", "TOKEN", "bearer token (visible in ps)")),
    valued("token-file", "FILE", "read the token from a file"),
    valued(
        "token-env",
        "VAR",
        "read the token from an environment variable",
    ),
    valued("root", "PATH", "endpoint mount path"),
];

pub static STORE: &[Flag] = &[
    valued(
        "url",
        "URL",
        "store base URL (default: https://storage.hazel.example)",
    ),
    secret(valued(
        "cookie",
        "VALUE",
        "session cookie header (visible in ps)",
    )),
    valued("cookie-file", "FILE", "read the session cookie from a file"),
    secret(valued("token", "TOKEN", "bearer token (visible in ps)")),
    valued("token-file", "FILE", "read the bearer token from a file"),
];

pub static DRY: &[Flag] = &[flag("dry-run", "print the change without writing")];

pub static FORCE: &[Flag] = &[flag("force", "skip the safety check")];

pub static CONFIRM: &[Flag] = &[flag("yes", "answer yes to prompts")];

pub static INSPECT: &[Flag] = &[
    valued("inspect", "HOST:PORT", "expose a CDP debugger"),
    valued("inspect-brk", "HOST:PORT", "pause before the entry module"),
];

pub fn group(name: &str) -> Option<&'static [Flag]> {
    match name {
        "output" => Some(OUTPUT),
        "transport" => Some(TRANSPORT),
        "store" => Some(STORE),
        "dry" => Some(DRY),
        "force" => Some(FORCE),
        "confirm" => Some(CONFIRM),
        "inspect" => Some(INSPECT),
        _ => None,
    }
}
