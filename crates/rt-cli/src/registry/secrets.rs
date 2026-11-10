//! Secret store commands.

use super::types::{
    cmd, enum_flag, example, file_flag, flag, opt, req, short, Command, Complete, Flag, Handler,
    Kind,
};

const PROVIDERS: &[&str] = &[
    "systemd/system",
    "systemd/user",
    "desktop",
    "file",
    "plaintext",
];

const PROVIDER: Flag = enum_flag("provider", "SCOPE", PROVIDERS, "secret store backend");

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["secrets", "info"],
        "show the store provider and key count",
        "jsrex secrets info [--json]",
        Handler::SecretsInfo,
        flag_groups = &["output"],
        flags = &[PROVIDER],
        examples = &[example(
            "jsrex secrets info",
            "provider, plugins, count and directory"
        )],
    ),
    cmd!(
        &["secrets", "list"],
        "list secret names (values masked)",
        "jsrex secrets list [--decrypt] [--json]",
        Handler::SecretsList,
        flag_groups = &["output"],
        flags = &[
            short(flag("decrypt", "show decrypted values"), 'd'),
            PROVIDER,
        ],
        examples = &[
            example("jsrex secrets list", "names only"),
            example("jsrex secrets list -d", "names and values"),
        ],
    ),
    cmd!(
        &["secrets", "get"],
        "print one secret value",
        "jsrex secrets get <key> [--provider SCOPE]",
        Handler::SecretsGet,
        positionals = &[req("key", "the secret name", Kind::Text, Complete::Secrets)],
        flag_groups = &["output"],
        flags = &[PROVIDER],
        examples = &[example(
            "jsrex secrets get github.token",
            "print only the value"
        )],
    ),
    cmd!(
        &["secrets", "set"],
        "create or replace a secret",
        "jsrex secrets set <key> (<value>|-) [--file FILE]",
        Handler::SecretsSet,
        positionals = &[
            req("key", "the secret name", Kind::Text, Complete::Secrets),
            opt(
                "value",
                "the value, or - for stdin",
                Kind::Value,
                Complete::None
            ),
        ],
        flag_groups = &["output"],
        flags = &[
            file_flag("file", "FILE", "read the value from a file"),
            PROVIDER
        ],
        examples = &[
            example(
                "jsrex secrets set github.token -",
                "read the value from stdin"
            ),
            example(
                "jsrex secrets set github.token --file ./token",
                "read a file"
            ),
        ],
        mutates = true,
    ),
    cmd!(
        &["secrets", "rm"],
        "delete a secret",
        "jsrex secrets rm <key>",
        Handler::SecretsRemove,
        positionals = &[req("key", "the secret name", Kind::Text, Complete::Secrets)],
        flag_groups = &["output"],
        flags = &[PROVIDER],
        examples = &[example(
            "jsrex secrets rm github.token",
            "delete one secret"
        )],
        mutates = true,
    ),
    cmd!(
        &["secrets", "migrate"],
        "re-encrypt the store with another provider",
        "jsrex secrets migrate <scope>",
        Handler::SecretsMigrate,
        positionals = &[req(
            "scope",
            "the target provider",
            Kind::Scope,
            Complete::Providers
        )],
        flag_groups = &["output"],
        examples = &[example(
            "jsrex secrets migrate systemd/user",
            "move the store"
        )],
        mutates = true,
    ),
];
