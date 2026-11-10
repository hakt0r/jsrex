//! Human help and the entry points for the JSON and Markdown projections.

mod machine;
mod reference;

use std::fmt::Write;

use super::suggest::nearest;
use super::types::{self, Command, Flag};
use super::{all, children, flags, lookup, topic};

pub fn run(args: &[String]) -> Result<(), String> {
    let options = Options::parse(args)?;
    if options.json {
        print!("{}", machine::document());
        return Ok(());
    }
    if options.markdown {
        print!("{}", reference::document());
        return Ok(());
    }
    print!("{}", human(&options.topic, options.advanced)?);
    Ok(())
}

#[cfg(test)]
pub(super) fn document() -> String {
    machine::document()
}

#[derive(Default)]
struct Options {
    json: bool,
    markdown: bool,
    advanced: bool,
    topic: Vec<String>,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        for arg in args {
            match arg.as_str() {
                "--json" => options.json = true,
                "--markdown" => options.markdown = true,
                "--advanced" | "--all" => options.advanced = true,
                other if other.starts_with('-') => {
                    return Err(format!("unknown help flag `{other}`"));
                }
                other => options.topic.push(other.to_string()),
            }
        }
        Ok(options)
    }
}

fn human(topic_path: &[String], advanced: bool) -> Result<String, String> {
    if topic_path.is_empty() {
        return Ok(index(advanced));
    }
    let words: Vec<&str> = topic_path.iter().map(String::as_str).collect();
    if let Some(topic) = topic(&words[0]) {
        return Ok(render_topic(topic));
    }
    if let Some(command) = lookup(&words) {
        return Ok(render_command(command, advanced));
    }
    let object = children(&words);
    if !object.is_empty() {
        return Ok(render_object(&words, &object, advanced));
    }
    Err(unknown(&words))
}

fn index(advanced: bool) -> String {
    let mut out = String::new();
    put(&mut out, "jsrex — a reactive JavaScript runtime");
    put(&mut out, "");
    put(&mut out, "USAGE");
    put(&mut out, "  jsrex [--inspect[=HOST:PORT]] <command>");
    put(&mut out, "  jsrex                      start the REPL");
    put(&mut out, "");
    put(&mut out, "COMMANDS");

    let mut seen: Vec<&str> = Vec::new();
    for command in all() {
        if command.hidden && !advanced {
            continue;
        }
        let Some(head) = command.path.first().copied() else {
            continue;
        };
        if command.path.len() == 1 {
            if seen.contains(&head) {
                continue;
            }
            seen.push(head);
            let label = command.path.join(" ");
            put(&mut out, &format!("  {:<12} {}", label, command.summary));
        }
    }
    for command in all() {
        if command.hidden && !advanced {
            continue;
        }
        let Some(head) = command.path.first().copied() else {
            continue;
        };
        if command.path.len() == 1 || seen.contains(&head) {
            continue;
        }
        seen.push(head);
        let verbs: Vec<&str> = children(&[head])
            .iter()
            .filter_map(|child| child.path.last().copied())
            .collect();
        put(&mut out, &format!("  {:<12} {}", head, verbs.join(", ")));
    }

    put(&mut out, "");
    put(&mut out, "WORKFLOWS");
    put(&mut out, "  run        jsrex run ./app.js");
    put(&mut out, "  add        jsrex add npm:preact@10");
    put(
        &mut out,
        "  deploy     jsrex deploy ./site --host site.example --node node1",
    );
    put(&mut out, "  inspect    jsrex cloud show app/auth");
    put(&mut out, "  apply      jsrex cloud apply --all --dry-run");
    put(&mut out, "");
    put(&mut out, "HELP");
    put(&mut out, "  jsrex help <command>       flags and examples");
    put(
        &mut out,
        "  jsrex help --json          the registry (stable schema)",
    );
    put(
        &mut out,
        "  jsrex help --markdown      the generated reference",
    );
    put(&mut out, "  jsrex complete bash|zsh|fish");
    put(&mut out, "");
    put(&mut out, "TOPICS");
    for topic in super::REGISTRY.topics {
        put(&mut out, &format!("  {:<12} {}", topic.name, topic.title));
    }
    out
}

fn render_object(prefix: &[&str], object: &[&'static Command], advanced: bool) -> String {
    let name = prefix.join(" ");
    let mut out = String::new();
    put(&mut out, &format!("jsrex {name}"));
    put(&mut out, "");
    put(&mut out, "VERBS");
    let visible: Vec<&Command> = object
        .iter()
        .copied()
        .filter(|command| advanced || !command.hidden)
        .collect();
    let width = visible
        .iter()
        .map(|command| last(command).len())
        .max()
        .unwrap_or(0);
    for command in visible {
        put(
            &mut out,
            &format!(
                "  {:<width$}  {}",
                last(command),
                command.summary,
                width = width
            ),
        );
    }
    put(&mut out, "");
    put(&mut out, "Run `jsrex help <verb>` for flags and examples.");
    out
}

fn render_command(command: &Command, advanced: bool) -> String {
    let mut out = String::new();
    put(&mut out, &format!("jsrex {}", command.path.join(" ")));
    put(&mut out, "");
    put(&mut out, &format!("  {}", command.summary));
    put(&mut out, "");
    put(&mut out, "USAGE");
    put(&mut out, &format!("  {}", command.usage));

    if !command.positionals.is_empty() {
        put(&mut out, "");
        put(&mut out, "ARGUMENTS");
        let width = command
            .positionals
            .iter()
            .map(|positional| positional.name.len())
            .max()
            .unwrap_or(0);
        for positional in command.positionals {
            put(
                &mut out,
                &format!(
                    "  {:<width$}  {}{}",
                    positional.name,
                    positional.summary,
                    if positional.required {
                        ""
                    } else {
                        " (optional)"
                    },
                    width = width,
                ),
            );
        }
    }

    let flags: Vec<&Flag> = flags(command)
        .into_iter()
        .filter(|flag| advanced || !flag.hidden)
        .collect();
    if !flags.is_empty() {
        put(&mut out, "");
        put(&mut out, "FLAGS");
        for flag in flags {
            put(&mut out, &format!("  {}", flag_line(flag)));
        }
    }

    if !command.examples.is_empty() {
        put(&mut out, "");
        put(&mut out, "EXAMPLES");
        for example in command.examples {
            put(&mut out, &format!("  {}", example.command));
            put(&mut out, &format!("      {}", example.summary));
        }
    }

    let mut notes = Vec::new();
    if command.context.node || command.context.app || command.context.cloud {
        notes.push(format!(
            "context: {}{}{}",
            if command.context.node { "node " } else { "" },
            if command.context.app { "app " } else { "" },
            if command.context.cloud { "cloud" } else { "" },
        ));
    }
    if let Some(auth) = &command.auth {
        notes.push(format!(
            "auth: {} {}",
            auth.operation,
            auth.scopes.join(", ")
        ));
    }
    if !command.aliases.is_empty() {
        let aliases: Vec<String> = command
            .aliases
            .iter()
            .map(|alias| format!("jsrex {}", alias.join(" ")))
            .collect();
        notes.push(format!("aliases: {}", aliases.join(", ")));
    }
    if let Some(note) = command.deprecated {
        notes.push(format!("deprecated: {note}"));
    }
    if !notes.is_empty() {
        put(&mut out, "");
        put(&mut out, "NOTES");
        for note in notes {
            put(&mut out, &format!("  {}", note.trim_end()));
        }
    }
    out
}

fn render_topic(topic: &types::Topic) -> String {
    let mut out = String::new();
    put(&mut out, &format!("# {}", topic.title));
    put(&mut out, "");
    put(&mut out, topic.body);
    out
}

fn flag_line(flag: &Flag) -> String {
    let mut line = String::new();
    line.push_str("--");
    line.push_str(flag.long);
    if let Some(value) = flag.value {
        line.push(' ');
        line.push_str(value);
    }
    if let Some(short) = flag.short {
        let _ = write!(line, " (-{short})");
    }
    line.push_str("  ");
    line.push_str(flag.summary);
    if let Some(default) = flag.default {
        let _ = write!(line, " (default {default})");
    }
    if flag.secret {
        line.push_str(" [secret]");
    }
    if flag.required {
        line.push_str(" [required]");
    }
    line
}

fn last(command: &Command) -> &'static str {
    command.path.last().copied().unwrap_or("")
}

fn put(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}

fn unknown(words: &[&str]) -> String {
    let joined = words.join(" ");
    let candidates: Vec<String> = all().map(|command| command.path.join(" ")).collect();
    match nearest(&joined, &candidates) {
        Some(name) => {
            format!("unknown command `{joined}`\n\ndid you mean `{name}`?\n\nRun `jsrex help`.")
        }
        None => format!("unknown command `{joined}`\n\nRun `jsrex help`."),
    }
}
