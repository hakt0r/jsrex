//! Completion protocol and the line-level candidate resolver.
//!
//! `jsrex complete --line BUFFER --point N` is the only hot path. It reads the
//! registry and local config, never the network, never the engine.

mod line;
mod providers;
mod shell;

#[cfg(test)]
mod tests;

use super::types::{Command, Complete, Flag};
use super::{children, flags, longest, lookup, prefix_exists};
use line::{answer_json, lex};
use providers::provider;

pub fn run(args: &[String]) -> Result<(), String> {
    let request = Request::parse(args)?;
    if let Some(line) = request.line {
        let answer = complete_line(&line, request.point.unwrap_or(line.len()));
        if request.json {
            print!("{}", answer_json(&answer));
        } else {
            for item in answer.items {
                println!("{}", item.value);
            }
        }
        return Ok(());
    }
    let shell = request
        .shell
        .or_else(|| request.positionals.first().cloned())
        .ok_or_else(|| "complete needs bash, zsh, fish or --line".to_string())?;
    print!("{}", shell::script(&shell)?);
    Ok(())
}

#[derive(Default)]
struct Request {
    line: Option<String>,
    point: Option<usize>,
    shell: Option<String>,
    json: bool,
    positionals: Vec<String>,
}

impl Request {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut request = Self::default();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--line" => request.line = Some(next(&mut iter, arg)?),
                "--point" => request.point = Some(parse_point(&next(&mut iter, arg)?)?),
                "--shell" => request.shell = Some(next(&mut iter, arg)?),
                "--json" => request.json = true,
                other if other.starts_with('-') => {
                    return Err(format!("unknown complete flag `{other}`"));
                }
                other => request.positionals.push(other.to_string()),
            }
        }
        Ok(request)
    }
}

fn next(iter: &mut std::slice::Iter<'_, String>, name: &str) -> Result<String, String> {
    iter.next()
        .cloned()
        .ok_or_else(|| format!("`{name}` needs a value"))
}

fn parse_point(value: &str) -> Result<usize, String> {
    value
        .parse()
        .map_err(|_| format!("`--point` needs a byte offset, got `{value}`"))
}

pub(super) struct Candidate {
    pub(super) value: String,
    pub(super) kind: &'static str,
    pub(super) description: String,
}

struct Answer {
    start: usize,
    end: usize,
    items: Vec<Candidate>,
}

fn complete_line(line: &str, point: usize) -> Answer {
    let lexed = lex(line, point);
    let mut tokens = lexed.tokens;
    if let Some(first) = tokens.first() {
        if first == "jsrex" || first.ends_with("/jsrex") {
            tokens.remove(0);
        }
    }
    let resolution = resolve(&tokens);
    let path: Vec<&str> = resolution.path.iter().map(String::as_str).collect();
    let command = command_of(&resolution.path);

    if let Some(flag) = resolution.pending {
        let items = provider(flag.complete, &lexed.current);
        return Answer {
            start: lexed.start,
            end: lexed.end,
            items: dedupe(items),
        };
    }

    let items = if let Some((name, value)) = lexed.current.split_once('=') {
        if name.starts_with("--") {
            match find_flag(command, name) {
                Some(flag) => provider(flag.complete, value)
                    .into_iter()
                    .map(|item| Candidate {
                        value: format!("{name}={}", item.value),
                        kind: item.kind,
                        description: item.description,
                    })
                    .collect(),
                None => Vec::new(),
            }
        } else {
            candidates(&path, command, &resolution.positionals, &lexed.current)
        }
    } else if lexed.current.starts_with('-') && lexed.current != "-" {
        flag_candidates(command, &lexed.current)
    } else {
        candidates(&path, command, &resolution.positionals, &lexed.current)
    };

    Answer {
        start: lexed.start,
        end: lexed.end,
        items: dedupe(items),
    }
}

fn candidates(
    path: &[&str],
    command: Option<&'static Command>,
    positionals: &[String],
    current: &str,
) -> Vec<Candidate> {
    let mut items = command_candidates(path, current);
    if let Some(command) = command {
        items.extend(positional_candidates(command, positionals.len(), current));
    }
    items
}

struct Resolution {
    path: Vec<String>,
    positionals: Vec<String>,
    pending: Option<&'static Flag>,
}

fn resolve(tokens: &[String]) -> Resolution {
    let mut path: Vec<String> = Vec::new();
    let mut positionals: Vec<String> = Vec::new();
    let mut pending: Option<&'static Flag> = None;
    for token in tokens {
        if pending.is_some() {
            pending = None;
            continue;
        }
        let mut candidate = path.clone();
        candidate.push(token.clone());
        let words: Vec<&str> = candidate.iter().map(String::as_str).collect();
        if prefix_exists(&words) {
            path = candidate;
            continue;
        }
        if token.starts_with('-') && token != "-" {
            let command = command_of(&path);
            if let Some(flag) = find_flag(command, token.split('=').next().unwrap_or(token)) {
                if flag.value.is_some() && !token.contains('=') {
                    pending = Some(flag);
                }
            }
            continue;
        }
        positionals.push(token.clone());
    }
    Resolution {
        path,
        positionals,
        pending,
    }
}

fn command_of(path: &[String]) -> Option<&'static Command> {
    let words: Vec<&str> = path.iter().map(String::as_str).collect();
    lookup(&words).or_else(|| longest(&words))
}

fn find_flag(command: Option<&Command>, name: &str) -> Option<&'static Flag> {
    let command = command?;
    flags(command).into_iter().find(|flag| {
        name == format!("--{}", flag.long)
            || flag
                .short
                .map(|short| name == format!("-{short}"))
                .unwrap_or(false)
    })
}

fn command_candidates(prefix: &[&str], current: &str) -> Vec<Candidate> {
    let mut items = Vec::new();
    if prefix.is_empty() {
        for command in super::all() {
            if command.hidden {
                continue;
            }
            if command.path.len() == 1 {
                items.push(command_candidate(command, current));
            }
            for alias in command.aliases {
                if alias.len() == 1 && !alias[0].starts_with('-') {
                    items.push(alias_candidate(alias, current));
                }
            }
        }
    } else {
        for command in children(prefix) {
            if command.hidden {
                continue;
            }
            items.push(command_candidate(command, current));
        }
        for command in super::all() {
            if command.hidden {
                continue;
            }
            for alias in command.aliases {
                if alias.len() == prefix.len() + 1
                    && alias.starts_with(prefix)
                    && !alias[prefix.len()].starts_with('-')
                {
                    items.push(alias_candidate(alias, current));
                }
            }
        }
    }
    items.into_iter().flatten().collect()
}

fn command_candidate(command: &Command, current: &str) -> Option<Candidate> {
    let value = command.path.last()?.to_string();
    matches(&value, current).then(|| Candidate {
        value,
        kind: "command",
        description: command.summary.to_string(),
    })
}

fn alias_candidate(alias: &[&str], current: &str) -> Option<Candidate> {
    let value = alias.last()?.to_string();
    matches(&value, current).then(|| Candidate {
        value,
        kind: "command",
        description: "alias".to_string(),
    })
}

fn flag_candidates(command: Option<&Command>, current: &str) -> Vec<Candidate> {
    let mut items = vec![Candidate {
        value: "--help".to_string(),
        kind: "flag",
        description: "show help".to_string(),
    }];
    if let Some(command) = command {
        for flag in flags(command) {
            if flag.hidden {
                continue;
            }
            let long = format!("--{}", flag.long);
            if matches(&long, current) {
                items.push(Candidate {
                    value: long,
                    kind: "flag",
                    description: flag_description(flag),
                });
            }
            if let Some(short) = flag.short {
                let short = format!("-{short}");
                if matches(&short, current) {
                    items.push(Candidate {
                        value: short,
                        kind: "flag",
                        description: flag.summary.to_string(),
                    });
                }
            }
        }
    }
    items
}

fn flag_description(flag: &Flag) -> String {
    let mut text = flag.summary.to_string();
    if let Some(value) = flag.value {
        text.push_str(" (");
        text.push_str(value);
        text.push(')');
    }
    if let Some(default) = flag.default {
        text.push_str(" [default ");
        text.push_str(default);
        text.push(']');
    }
    text
}

fn positional_candidates(command: &Command, index: usize, current: &str) -> Vec<Candidate> {
    let Some(positional) = command.positionals.get(index).or_else(|| {
        command
            .positionals
            .last()
            .filter(|positional| positional.variadic)
    }) else {
        return Vec::new();
    };
    let complete = match positional.complete {
        Complete::None => match positional.kind {
            super::types::Kind::Node => Complete::Nodes,
            super::types::Kind::Host => Complete::Hosts,
            super::types::Kind::Dir => Complete::Dirs,
            super::types::Kind::File => Complete::Files,
            super::types::Kind::KindName
            | super::types::Kind::Selector
            | super::types::Kind::Zone => Complete::Kinds,
            super::types::Kind::Scope => Complete::Scopes,
            _ => Complete::None,
        },
        complete => complete,
    };
    provider(complete, current)
}

pub(super) fn matches(value: &str, prefix: &str) -> bool {
    prefix.is_empty() || value.starts_with(prefix)
}

fn dedupe(mut items: Vec<Candidate>) -> Vec<Candidate> {
    items.sort_by(|left, right| left.value.cmp(&right.value));
    items.dedup_by(|left, right| left.value == right.value);
    items
}
