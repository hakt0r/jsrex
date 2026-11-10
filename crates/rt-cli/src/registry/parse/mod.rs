//! The parser toolkit: route argv to a registry command, then parse it.
//!
//! Every command's flags, arity, defaults, enums, conflicts and requirements
//! come from [`Command`]. There is no second flag list to keep in sync.

use super::suggest::nearest;
use super::types::{Command, Flag, Kind};
use super::{all, flags};

mod error;
pub use error::ParseError;

const RETIRED_ALIASES: &[(&str, &str)] = &[
    ("remove", "rm"),
    ("node remove", "node rm"),
    ("secrets remove", "secrets rm"),
];

pub struct Routed<'a> {
    pub command: &'static Command,
    pub rest: &'a [String],
}

pub struct Parsed {
    pub command: &'static Command,
    pub flags: Vec<(&'static Flag, Option<String>)>,
    pub positionals: Vec<String>,
}

impl Parsed {
    pub fn present(&self, long: &str) -> bool {
        self.flags.iter().any(|(flag, _)| flag.long == long)
    }

    pub fn boolean(&self, long: &str) -> bool {
        self.present(long)
    }

    pub fn value(&self, long: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(flag, _)| flag.long == long)
            .and_then(|(_, value)| value.as_deref())
            .or_else(|| self.spec(long).and_then(|flag| flag.default))
    }

    pub fn values(&self, long: &str) -> Vec<&str> {
        self.flags
            .iter()
            .filter(|(flag, _)| flag.long == long)
            .filter_map(|(_, value)| value.as_deref())
            .collect()
    }

    pub fn positional(&self, index: usize) -> Option<&str> {
        self.positionals.get(index).map(String::as_str)
    }

    pub fn require_flag(&self, long: &str) -> Result<&str, ParseError> {
        self.value(long).ok_or_else(|| ParseError::MissingFlag {
            command: name(self.command),
            flag: long.to_string(),
        })
    }

    pub fn require_positional(&self, index: usize) -> Result<&str, ParseError> {
        self.positional(index)
            .ok_or_else(|| ParseError::MissingPositional {
                command: name(self.command),
                positional: self
                    .command
                    .positionals
                    .get(index)
                    .map(|positional| positional.name.to_string())
                    .unwrap_or_else(|| format!("#{}", index + 1)),
            })
    }

    fn spec(&self, long: &str) -> Option<&'static Flag> {
        flags(self.command)
            .into_iter()
            .find(|flag| flag.long == long)
    }
}

pub fn route<'a>(argv: &'a [String]) -> Result<Routed<'a>, ParseError> {
    let mut best: Option<(&'static Command, usize)> = None;
    for command in all() {
        for path in std::iter::once(command.path).chain(command.aliases.iter().copied()) {
            if path.len() <= argv.len()
                && path
                    .iter()
                    .zip(argv.iter())
                    .all(|(left, right)| *left == right.as_str())
            {
                let better = best.map(|(_, length)| path.len() > length).unwrap_or(true);
                if better {
                    best = Some((command, path.len()));
                }
            }
        }
    }
    if let Some((command, length)) = best {
        return Ok(Routed {
            command,
            rest: &argv[length..],
        });
    }
    if let Some(nearest) = retired(argv) {
        let name = argv.join(" ");
        return Err(ParseError::UnknownCommand {
            name,
            nearest: Some(nearest.to_string()),
        });
    }
    if let Some((prefix, matched)) = partial(argv) {
        let name = argv[..=matched.min(argv.len() - 1)].join(" ");
        let prefix: Vec<&str> = prefix.iter().map(String::as_str).collect();
        let mut candidates = Vec::new();
        for command in all() {
            for path in std::iter::once(command.path).chain(command.aliases.iter().copied()) {
                if path.len() > prefix.len() && path.starts_with(&prefix) {
                    candidates.push(path.last().copied().unwrap_or_default().to_string());
                }
            }
        }
        let token = argv.get(prefix.len()).cloned().unwrap_or_default();
        let nearest =
            nearest(&token, &candidates).map(|name| format!("{} {name}", prefix.join(" ")));
        return Err(ParseError::UnknownCommand { name, nearest });
    }
    let name = argv.first().cloned().unwrap_or_default();
    let nearest = nearest_command(&name);
    Err(ParseError::UnknownCommand { name, nearest })
}

fn nearest_command(name: &str) -> Option<String> {
    if name.starts_with('-') {
        let query = name.trim_start_matches('-').to_ascii_lowercase();
        let canonical: Vec<String> = all().map(|command| command.path.join(" ")).collect();
        if !query.is_empty() {
            if let Some(found) = canonical
                .iter()
                .find(|candidate| candidate.starts_with(&query))
            {
                return Some(found.clone());
            }
        }
        return nearest(&query, &canonical);
    }
    let mut candidates: Vec<String> = all().map(|command| command.path.join(" ")).collect();
    candidates.extend(
        all()
            .flat_map(|command| command.aliases.iter())
            .map(|alias| alias.join(" ")),
    );
    nearest(name, &candidates)
}

fn retired(argv: &[String]) -> Option<&'static str> {
    RETIRED_ALIASES
        .iter()
        .find(|(old, _)| {
            let words: Vec<&str> = old.split(' ').collect();
            argv.len() >= words.len() && words.iter().zip(argv).all(|(word, arg)| *word == arg)
        })
        .map(|(_, new)| *new)
}

fn partial(argv: &[String]) -> Option<(Vec<String>, usize)> {
    let mut best = 0usize;
    for command in all() {
        for path in std::iter::once(command.path).chain(command.aliases.iter().copied()) {
            let matched = path
                .iter()
                .zip(argv.iter())
                .take_while(|(left, right)| **left == right.as_str())
                .count();
            if matched > best && matched < path.len() {
                best = matched;
            }
        }
    }
    (best > 0).then(|| (argv[..best].to_vec(), best))
}

pub fn parse(argv: &[String]) -> Result<Parsed, ParseError> {
    let routed = route(argv)?;
    parse_rest(routed.command, routed.rest)
}

pub fn parse_rest(command: &'static Command, argv: &[String]) -> Result<Parsed, ParseError> {
    let mut parsed = Parsed {
        command,
        flags: Vec::new(),
        positionals: Vec::new(),
    };
    let mut index = 0;
    let mut end_of_flags = false;
    while index < argv.len() {
        let token = &argv[index];
        if end_of_flags {
            push_positional(&mut parsed, token)?;
            index += 1;
            continue;
        }
        if token == "--" {
            end_of_flags = true;
            index += 1;
            continue;
        }
        if let Some(long) = token.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            let flag = find_flag(command, name).ok_or_else(|| unknown_flag(command, name))?;
            let value = value_of(flag, inline, argv, &mut index)?;
            record(&mut parsed, flag, value)?;
            index += 1;
            continue;
        }
        if let Some(flag) = find_short(command, token) {
            let inline = inline_short(token);
            let value = value_of(flag, inline, argv, &mut index)?;
            record(&mut parsed, flag, value)?;
            index += 1;
            continue;
        }
        if token.starts_with('-') && token != "-" && !is_negative(token) {
            return Err(unknown_short(command, token));
        }
        push_positional(&mut parsed, token)?;
        index += 1;
    }
    validate(command, &parsed)?;
    Ok(parsed)
}

fn value_of(
    flag: &'static Flag,
    inline: Option<String>,
    argv: &[String],
    index: &mut usize,
) -> Result<Option<String>, ParseError> {
    if flag.value.is_none() {
        return match inline {
            Some(_) => Err(ParseError::UnexpectedValue {
                flag: flag.long.to_string(),
            }),
            None => Ok(None),
        };
    }
    if let Some(value) = inline {
        return Ok(Some(value));
    }
    *index += 1;
    argv.get(*index)
        .cloned()
        .map(Some)
        .ok_or_else(|| ParseError::MissingValue {
            flag: flag.long.to_string(),
        })
}

fn record(
    parsed: &mut Parsed,
    flag: &'static Flag,
    value: Option<String>,
) -> Result<(), ParseError> {
    if !flag.repeatable && parsed.flags.iter().any(|(seen, _)| seen.long == flag.long) {
        return Err(ParseError::RepeatedFlag {
            flag: flag.long.to_string(),
        });
    }
    if let Some(value) = &value {
        if !flag.values.is_empty() && !flag.values.contains(&value.as_str()) {
            return Err(ParseError::InvalidValue {
                flag: flag.long.to_string(),
                value: value.clone(),
                allowed: flag.values,
            });
        }
        if matches!(flag.kind, Kind::Number | Kind::Duration) {
            let number = value
                .parse::<u64>()
                .map_err(|_| ParseError::InvalidNumber {
                    flag: flag.long.to_string(),
                    value: value.clone(),
                })?;
            if flag.kind == Kind::Duration && number == 0 {
                return Err(ParseError::InvalidNumber {
                    flag: flag.long.to_string(),
                    value: value.clone(),
                });
            }
        }
    }
    parsed.flags.push((flag, value));
    Ok(())
}

fn push_positional(parsed: &mut Parsed, token: &str) -> Result<(), ParseError> {
    let fixed = parsed
        .command
        .positionals
        .iter()
        .filter(|positional| !positional.variadic)
        .count();
    let variadic = parsed
        .command
        .positionals
        .last()
        .map(|positional| positional.variadic)
        .unwrap_or(false);
    if parsed.positionals.len() >= fixed && !variadic {
        return Err(ParseError::TooManyPositionals {
            command: name(parsed.command),
            usage: parsed.command.usage,
        });
    }
    parsed.positionals.push(token.to_string());
    Ok(())
}

fn validate(command: &'static Command, parsed: &Parsed) -> Result<(), ParseError> {
    for (index, positional) in command.positionals.iter().enumerate() {
        if positional.required && parsed.positional(index).is_none() {
            return Err(ParseError::MissingPositional {
                command: name(command),
                positional: positional.name.to_string(),
            });
        }
    }
    for flag in flags(command) {
        if flag.required && !parsed.present(flag.long) {
            return Err(ParseError::MissingFlag {
                command: name(command),
                flag: flag.long.to_string(),
            });
        }
        if !parsed.present(flag.long) {
            continue;
        }
        for conflict in flag.conflicts {
            if parsed.present(conflict) {
                return Err(ParseError::Conflict {
                    left: flag.long.to_string(),
                    right: (*conflict).to_string(),
                });
            }
        }
        for required in flag.requires {
            if !parsed.present(required) {
                return Err(ParseError::MissingRequired {
                    flag: flag.long.to_string(),
                    requires: (*required).to_string(),
                });
            }
        }
    }
    Ok(())
}

fn find_flag(command: &Command, name: &str) -> Option<&'static Flag> {
    flags(command).into_iter().find(|flag| flag.long == name)
}

fn find_short(command: &Command, token: &str) -> Option<&'static Flag> {
    let short = token.chars().nth(1)?;
    flags(command)
        .into_iter()
        .find(|flag| flag.short == Some(short))
}

fn inline_short(token: &str) -> Option<String> {
    let rest: String = token.chars().skip(2).collect();
    if rest.is_empty() {
        None
    } else {
        Some(rest.trim_start_matches('=').to_string())
    }
}

fn unknown_flag(command: &Command, name: &str) -> ParseError {
    let mut candidates = Vec::new();
    for flag in flags(command) {
        candidates.push(format!("--{}", flag.long));
        if let Some(short) = flag.short {
            candidates.push(format!("-{short}"));
        }
    }
    let flag = format!("--{name}");
    ParseError::UnknownFlag {
        command: name_of(command),
        nearest: nearest(&flag, &candidates),
        flag,
    }
}

fn unknown_short(command: &Command, token: &str) -> ParseError {
    let mut candidates = Vec::new();
    for flag in flags(command) {
        if let Some(short) = flag.short {
            candidates.push(format!("-{short}"));
        }
    }
    ParseError::UnknownFlag {
        command: name_of(command),
        nearest: nearest(token, &candidates),
        flag: token.to_string(),
    }
}

fn is_negative(token: &str) -> bool {
    let mut chars = token.chars();
    chars.next() == Some('-')
        && chars
            .next()
            .map(|value| value.is_ascii_digit() || value == '.')
            .unwrap_or(false)
}

fn name(command: &'static Command) -> String {
    name_of(command)
}

fn name_of(command: &Command) -> String {
    command.path.join(" ")
}

#[cfg(test)]
mod tests;
