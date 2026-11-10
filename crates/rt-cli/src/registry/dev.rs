//! `jsrex dev` — development conveniences that touch the host once.
//!
//! `bless` puts a file capability on the jsrex binary so an ordinary user
//! service can bind low ports (the FEMTA trick, now in the runtime CLI).

use super::types::{cmd, example, file_flag, valued, Command, Handler};

const BIN: super::types::Flag = file_flag(
    "bin",
    "PATH",
    "the jsrex binary (default: config.json `bin` or /usr/local/bin/jsrex)",
);

const CAPABILITY: super::types::Flag = valued(
    "capability",
    "CAP",
    "file capability (default: cap_net_bind_service)",
);

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["dev", "bless"],
        "grant the jsrex binary a file capability",
        "jsrex dev bless [--bin PATH] [--capability CAP]",
        Handler::DevBless,
        flags = &[BIN, CAPABILITY],
        examples = &[
            example("jsrex dev bless", "allow 80/443 from a user service"),
            example(
                "jsrex dev bless --capability cap_net_admin",
                "a broader capability, deliberately"
            ),
        ],
        mutates = true,
    ),
    cmd!(
        &["dev", "caps"],
        "show the jsrex binary's file capabilities",
        "jsrex dev caps [--bin PATH]",
        Handler::DevCaps,
        flags = &[BIN],
        examples = &[example("jsrex dev caps", "getcap the binary")],
    ),
    cmd!(
        &["dev", "unbless"],
        "remove the jsrex binary's file capability",
        "jsrex dev unbless [--bin PATH]",
        Handler::DevUnbless,
        flags = &[BIN],
        examples = &[example(
            "jsrex dev unbless",
            "restore an unprivileged binary"
        )],
        mutates = true,
    ),
];
