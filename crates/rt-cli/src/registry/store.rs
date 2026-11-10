//! Store commands: a thin HTTP client over bucket storage.

use super::types::{
    cmd, example, file_flag, number, opt, req, short, valued, Command, Complete, Handler, Kind,
};

pub static COMMANDS: &[Command] = &[
    cmd!(
        &["store", "ls"],
        "list objects in a bucket, or visible buckets",
        "jsrex store ls [bucket] [--prefix P] [--delimiter D] [--max-keys N] [--json]",
        Handler::StoreLs,
        positionals = &[opt(
            "bucket",
            "the bucket to list (omit for visible buckets)",
            Kind::Text,
            Complete::None
        )],
        flag_groups = &["output", "store"],
        flags = &[
            valued("prefix", "P", "only keys under this prefix"),
            valued(
                "delimiter",
                "D",
                "group keys at this delimiter (default: /)"
            ),
            number(valued("max-keys", "N", "maximum keys to return")),
        ],
        examples = &[
            example("jsrex store ls", "visible buckets"),
            example(
                "jsrex store ls media --prefix 2026/",
                "one bucket under a prefix"
            ),
        ],
    ),
    cmd!(
        &["store", "buckets"],
        "list visible buckets",
        "jsrex store buckets [--json]",
        Handler::StoreBuckets,
        flag_groups = &["output", "store"],
        examples = &[example("jsrex store buckets", "bucket names")],
    ),
    cmd!(
        &["store", "put"],
        "upload a file as an object",
        "jsrex store put <file> <bucket>/<key> [--type MIME]",
        Handler::StorePut,
        positionals = &[
            req(
                "file",
                "the local file to upload",
                Kind::File,
                Complete::Files
            ),
            req("target", "<bucket>/<key>", Kind::Text, Complete::None),
        ],
        flag_groups = &["output", "store"],
        flags = &[valued(
            "type",
            "MIME",
            "content type (default: application/octet-stream)",
        )],
        examples = &[example(
            "jsrex store put logo.png media/logo.png --type image/png",
            "upload and print the ETag",
        )],
        mutates = true,
    ),
    cmd!(
        &["store", "get"],
        "download an object",
        "jsrex store get <bucket>/<key> [-o FILE]",
        Handler::StoreGet,
        positionals = &[req("target", "<bucket>/<key>", Kind::Text, Complete::None)],
        flag_groups = &["output", "store"],
        flags = &[short(
            file_flag("out", "FILE", "write the object to FILE instead of stdout"),
            'o',
        )],
        examples = &[
            example(
                "jsrex store get media/logo.png -o logo.png",
                "download to a file"
            ),
            example("jsrex store get media/logo.png | wc -c", "stream to stdout"),
        ],
    ),
    cmd!(
        &["store", "stat"],
        "show an object's size and metadata",
        "jsrex store stat <bucket>/<key>",
        Handler::StoreStat,
        positionals = &[req("target", "<bucket>/<key>", Kind::Text, Complete::None)],
        flag_groups = &["output", "store"],
        examples = &[example(
            "jsrex store stat media/logo.png",
            "size, ETag, dates"
        )],
    ),
    cmd!(
        &["store", "rm"],
        "delete an object",
        "jsrex store rm <bucket>/<key>",
        Handler::StoreRm,
        positionals = &[req("target", "<bucket>/<key>", Kind::Text, Complete::None)],
        flag_groups = &["output", "store"],
        examples = &[example(
            "jsrex store rm media/logo.png",
            "delete one object"
        )],
        mutates = true,
    ),
    cmd!(
        &["store", "url"],
        "print an object's URL",
        "jsrex store url <bucket>/<key>",
        Handler::StoreUrl,
        positionals = &[req("target", "<bucket>/<key>", Kind::Text, Complete::None)],
        flag_groups = &["output", "store"],
        examples = &[example(
            "jsrex store url media/logo.png",
            "the resolved object URL"
        )],
    ),
    cmd!(
        &["store", "tree"],
        "print every key in a bucket",
        "jsrex store tree <bucket> [--prefix P] [--json]",
        Handler::StoreTree,
        positionals = &[req(
            "bucket",
            "the bucket to walk",
            Kind::Text,
            Complete::None
        )],
        flag_groups = &["output", "store"],
        flags = &[
            valued("prefix", "P", "only keys under this prefix"),
            number(valued("max-keys", "N", "maximum keys to return")),
        ],
        examples = &[example(
            "jsrex store tree media --prefix 2026/",
            "a flat key listing"
        )],
    ),
];
