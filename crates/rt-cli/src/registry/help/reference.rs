//! `help --markdown`: the generated reference.

use std::fmt::Write;

use super::super::{all, flags};
use crate::registry::types::Flag;

pub(super) fn document() -> String {
    let mut out = String::new();
    push(&mut out, "# CLI reference");
    push(&mut out, "");
    push(
        &mut out,
        "Generated from the command registry. Do not edit by hand.",
    );
    for command in all() {
        push(&mut out, "");
        push(&mut out, &format!("## `{}`", command.usage));
        push(&mut out, "");
        push(&mut out, command.summary);
        if !command.positionals.is_empty() {
            push(&mut out, "");
            push(&mut out, "| argument | description |");
            push(&mut out, "| --- | --- |");
            for positional in command.positionals {
                push(
                    &mut out,
                    &format!("| `{}` | {} |", positional.name, positional.summary),
                );
            }
        }
        let flags = flags(command);
        if !flags.is_empty() {
            push(&mut out, "");
            push(&mut out, "| flag | description |");
            push(&mut out, "| --- | --- |");
            for flag in flags {
                push(
                    &mut out,
                    &format!("| `{}` | {} |", flag_markdown(flag), flag.summary),
                );
            }
        }
        if !command.examples.is_empty() {
            push(&mut out, "");
            push(&mut out, "```sh");
            for example in command.examples {
                push(&mut out, example.command);
            }
            push(&mut out, "```");
        }
    }
    out
}

fn flag_markdown(flag: &Flag) -> String {
    let mut line = format!("--{}", flag.long);
    if let Some(value) = flag.value {
        let _ = write!(line, " {}", value);
    }
    if let Some(short) = flag.short {
        let _ = write!(line, ", -{short}");
    }
    line
}

fn push(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}
