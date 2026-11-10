//! `jsrex login` — obtain a registry credential through browser SSO.

use super::types::{
    cmd, enum_flag, example, flag, number, opt, valued, Command, Complete, Handler, Kind,
};

pub static COMMANDS: &[Command] = &[cmd!(
    &["login"],
    "sign in to a registry with the browser",
    "jsrex login [host] [--engine podman|docker] [--print] [--no-open] [--timeout SECONDS]",
    Handler::Login,
    positionals = &[opt(
        "host",
        "the registry host (default: containers.hazel.example)",
        Kind::Text,
        Complete::None
    )],
    flags = &[
        enum_flag(
            "engine",
            "ENGINE",
            &["podman", "docker"],
            "the container CLI (default: podman)"
        ),
        flag("print", "print the token instead of signing in"),
        flag("no-open", "do not launch a browser"),
        number(valued(
            "timeout",
            "SECONDS",
            "wait this long for approval (default: 300)"
        )),
    ],
    examples = &[
        example("jsrex login", "sign in to containers.hazel.example"),
        example(
            "jsrex login --engine docker --print",
            "docker, token to stdout"
        ),
    ],
    mutates = true,
)];
