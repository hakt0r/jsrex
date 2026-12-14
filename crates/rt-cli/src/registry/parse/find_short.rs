use super::*;

pub(crate) fn find_short(command: &Command, token: &str) -> Option<&'static Flag> {
    let short = token.chars().nth(1)?;
    flags(command)
        .into_iter()
        .find(|flag| flag.short == Some(short))
}


pub(crate) fn inline_short(token: &str) -> Option<String> {
    let rest: String = token.chars().skip(2).collect();
    if rest.is_empty() {
        None
    } else {
        Some(rest.trim_start_matches('=').to_string())
    }
}


pub(crate) fn unknown_flag(command: &Command, name: &str) -> ParseError {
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


pub(crate) fn unknown_short(command: &Command, token: &str) -> ParseError {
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


pub(crate) fn is_negative(token: &str) -> bool {
    let mut chars = token.chars();
    chars.next() == Some('-')
        && chars
            .next()
            .map(|value| value.is_ascii_digit() || value == '.')
            .unwrap_or(false)
}


pub(crate) fn name(command: &'static Command) -> String {
    name_of(command)
}


pub(crate) fn name_of(command: &Command) -> String {
    command.path.join(" ")
}
