//! Module commands: inspect and refresh the installed `rt:` modules.

use super::types::{cmd, dir_flag, example, flag, Command, Handler};

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["modules"],
        "list installed or available `rt:` modules",
        "jsrex modules [--remote] [--from SOURCE] [--tui] [--json]",
        Handler::ModuleList,
        flags = &[
            flag("remote", "list the modules at the download source"),
            dir_flag("from", "SOURCE", "modules directory or HTTP(S) base URL"),
            flag("tui", "animated parallel download dashboard"),
            flag("json", "machine-readable output"),
        ],
        examples = &[
            example("jsrex modules", "specifier, file and hash status"),
            example("jsrex modules --json", "the manifest as JSON"),
            example(
                "jsrex modules --remote --from https://host/jsrex/44964950",
                "what the release offers",
            ),
        ],
    ),
    cmd!(
        &["upgrade"],
        "re-hash and reinstall installed modules",
        "jsrex upgrade [--from DIR] [--tui] [--json]",
        Handler::ModuleUpgrade,
        flags = &[
            dir_flag("from", "SOURCE", "reinstall from this directory or URL"),
            flag("tui", "animated parallel download dashboard"),
            flag("json", "machine-readable output"),
        ],
        examples = &[
            example("jsrex upgrade", "drop missing files and re-hash the rest"),
            example(
                "jsrex upgrade --from ./dist/modules",
                "reinstall from a fresh build",
            ),
        ],
        mutates = true,
    ),
];
