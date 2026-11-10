//! Static ESM import discovery for compiled bundles.
//!
//! A deliberately small scanner: it recognises the four import forms a bundle
//! graph needs (`import … from`, side-effect `import`, `export … from`, and a
//! literal `import(…)`) without being a JavaScript parser. Comments, strings
//! and regex literals are skipped so their contents never become edges.

use std::collections::{HashMap, HashSet, VecDeque};

const EXTENSIONS: &[&str] = &[".js", ".mjs", ".jsx"];
const STATEMENT_WORDS: &[&str] = &[
    "import", "export", "const", "let", "var", "function", "class",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token<'a> {
    Word(&'a str),
    Str(&'a str),
    Punct(u8),
}

/// Every module specifier in the code of `source`, in source order.
pub fn scan_imports(source: &str) -> Vec<String> {
    let tokens = tokenize(source);
    let mut found = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        at = match tokens[at] {
            Token::Word("import") => take_import(&tokens, at, &mut found),
            Token::Word("export") => take_from(&tokens, at + 1, &mut found),
            _ => at + 1,
        };
    }
    found
}

/// Root-relative candidate paths for `specifier`, probed in order.
///
/// Non-file specifiers (`rt:`, URLs, bare packages) yield nothing, as do paths
/// that escape the bundle root.
pub fn resolve_candidates(importer: &str, specifier: &str) -> Vec<String> {
    let Some(base) = import_base(importer, specifier) else {
        return Vec::new();
    };
    probe(base)
}

/// The entry plus every path reachable from it through static imports.
pub fn reachable(files: &HashMap<&str, &[u8]>, entry: &str) -> HashSet<String> {
    let mut keep = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(entry.to_string());
    while let Some(path) = queue.pop_front() {
        if !keep.insert(path.clone()) {
            continue;
        }
        let Some(source) = files
            .get(path.as_str())
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
        else {
            continue;
        };
        for specifier in scan_imports(source) {
            if let Some(target) = resolve_target(files, &path, &specifier) {
                queue.push_back(target);
            }
        }
    }
    keep
}

fn resolve_target(files: &HashMap<&str, &[u8]>, importer: &str, specifier: &str) -> Option<String> {
    resolve_candidates(importer, specifier)
        .into_iter()
        .find(|candidate| files.contains_key(candidate.as_str()))
}

fn take_import(tokens: &[Token<'_>], at: usize, found: &mut Vec<String>) -> usize {
    match tokens.get(at + 1) {
        Some(Token::Str(specifier)) => take_specifier(found, specifier, at + 2),
        Some(Token::Punct(b'(')) => take_dynamic(tokens, at + 2, found),
        Some(Token::Punct(b'.')) => at + 2,
        _ => take_from(tokens, at + 1, found),
    }
}

fn take_dynamic(tokens: &[Token<'_>], at: usize, found: &mut Vec<String>) -> usize {
    match tokens.get(at) {
        Some(Token::Str(specifier)) => take_specifier(found, specifier, at + 1),
        _ => at,
    }
}

fn take_specifier(found: &mut Vec<String>, specifier: &str, next: usize) -> usize {
    found.push(specifier.to_string());
    next
}

fn take_from(tokens: &[Token<'_>], from: usize, found: &mut Vec<String>) -> usize {
    for at in from..tokens.len() {
        match tokens[at] {
            Token::Word("from") => {
                if let Some(Token::Str(specifier)) = tokens.get(at + 1) {
                    found.push(specifier.to_string());
                    return at + 2;
                }
            }
            Token::Punct(b';') => return at + 1,
            Token::Word(word) if STATEMENT_WORDS.contains(&word) => return at,
            _ => {}
        }
    }
    tokens.len()
}

fn import_base(importer: &str, specifier: &str) -> Option<String> {
    if !is_relative_module(specifier) {
        return None;
    }
    let mut parts = if specifier.starts_with('/') {
        Vec::new()
    } else {
        parent_parts(importer)
    };
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    match parts.is_empty() {
        true => None,
        false => Some(parts.join("/")),
    }
}

fn is_relative_module(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/')
}

fn parent_parts(importer: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = importer
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    parts.pop();
    parts
}

fn probe(base: String) -> Vec<String> {
    if has_extension(&base) {
        return vec![base];
    }
    let mut candidates: Vec<String> = EXTENSIONS
        .iter()
        .map(|extension| format!("{base}{extension}"))
        .collect();
    candidates.push(base);
    candidates
}

fn has_extension(path: &str) -> bool {
    match path.rsplit('/').next() {
        Some(name) => name.contains('.'),
        None => false,
    }
}

fn tokenize(source: &str) -> Vec<Token<'_>> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        at = skip_trivia(bytes, at);
        let Some((token, next)) = token_at(source, at, tokens.last().copied()) else {
            at += 1;
            continue;
        };
        tokens.push(token);
        at = next;
    }
    tokens
}

fn token_at<'a>(
    source: &'a str,
    at: usize,
    previous: Option<Token<'a>>,
) -> Option<(Token<'a>, usize)> {
    let byte = *source.as_bytes().get(at)?;
    match byte {
        b'\'' | b'"' => string_at(source, at, byte).map(|(text, next)| (Token::Str(text), next)),
        b'`' => template_at(source, at),
        b'/' if accepts_regex(previous) => {
            regex_at(source.as_bytes(), at).map(|next| (Token::Punct(b'/'), next))
        }
        _ if is_word_start(byte) => Some(word_at(source, at)),
        _ => Some((Token::Punct(byte), at + 1)),
    }
}

fn accepts_regex(previous: Option<Token<'_>>) -> bool {
    match previous {
        None => true,
        Some(Token::Str(_)) => false,
        Some(Token::Word(word)) => matches!(
            word,
            "return"
                | "typeof"
                | "instanceof"
                | "in"
                | "of"
                | "new"
                | "delete"
                | "void"
                | "throw"
                | "case"
                | "do"
                | "else"
        ),
        Some(Token::Punct(byte)) => !matches!(byte, b')' | b']' | b'}' | b'.'),
    }
}

fn string_at(source: &str, at: usize, quote: u8) -> Option<(&str, usize)> {
    let bytes = source.as_bytes();
    let mut index = at + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return Some((&source[at + 1..index], index + 1)),
            _ => index += 1,
        }
    }
    None
}

fn template_at(source: &str, at: usize) -> Option<(Token<'_>, usize)> {
    let bytes = source.as_bytes();
    let mut index = at + 1;
    let mut interpolated = false;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'$' if bytes.get(index + 1) == Some(&b'{') => {
                interpolated = true;
                index += 2;
            }
            b'`' => {
                let token = match interpolated {
                    true => Token::Punct(b'`'),
                    false => Token::Str(&source[at + 1..index]),
                };
                return Some((token, index + 1));
            }
            _ => index += 1,
        }
    }
    None
}

fn regex_at(bytes: &[u8], at: usize) -> Option<usize> {
    let mut index = at + 1;
    let mut in_class = false;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'[' => {
                in_class = true;
                index += 1;
            }
            b']' => {
                in_class = false;
                index += 1;
            }
            b'/' if !in_class => return Some(skip_flags(bytes, index + 1)),
            b'\n' => return None,
            _ => index += 1,
        }
    }
    None
}

fn skip_flags(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() && bytes[at].is_ascii_alphabetic() {
        at += 1;
    }
    at
}

fn skip_trivia(bytes: &[u8], from: usize) -> usize {
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            byte if byte.is_ascii_whitespace() => at += 1,
            b'#' if at == 0 && bytes.get(1) == Some(&b'!') => at = skip_line(bytes, at),
            b'/' if bytes.get(at + 1) == Some(&b'/') => at = skip_line(bytes, at),
            b'/' if bytes.get(at + 1) == Some(&b'*') => at = skip_block(bytes, at),
            _ => break,
        }
    }
    at
}

fn skip_line(bytes: &[u8], from: usize) -> usize {
    match bytes[from..].iter().position(|byte| *byte == b'\n') {
        Some(offset) => from + offset + 1,
        None => bytes.len(),
    }
}

fn skip_block(bytes: &[u8], from: usize) -> usize {
    match bytes[from + 2..].windows(2).position(|pair| pair == b"*/") {
        Some(offset) => from + 2 + offset + 2,
        None => bytes.len(),
    }
}

fn word_at(source: &str, at: usize) -> (Token<'_>, usize) {
    let bytes = source.as_bytes();
    let mut end = at + 1;
    while end < bytes.len() && is_word_byte(bytes[end]) {
        end += 1;
    }
    (Token::Word(&source[at..end]), end)
}

fn is_word_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

#[cfg(test)]
mod tests;
