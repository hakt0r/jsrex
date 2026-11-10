//! Quote-aware shell-line lexing and the JSON answer envelope.

use super::Answer;

pub(super) struct Lexed {
    pub(super) tokens: Vec<String>,
    pub(super) current: String,
    pub(super) start: usize,
    pub(super) end: usize,
}

pub(super) fn lex(line: &str, point: usize) -> Lexed {
    let point = point.min(line.len());
    let prefix = line.get(..point).unwrap_or(line);
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut current_start: Option<usize> = None;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, ch) in prefix.char_indices() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(open) = quote {
            if ch == open {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '\'' || ch == '"' {
            quote = Some(ch);
            current_start.get_or_insert(index);
            continue;
        }
        if ch.is_whitespace() {
            if current_start.is_some() {
                tokens.push(std::mem::take(&mut current));
                current_start = None;
            }
            continue;
        }
        current_start.get_or_insert(index);
        current.push(ch);
    }

    let (current, start) = match current_start {
        Some(start) => (current, start),
        None => (String::new(), point),
    };
    Lexed {
        tokens,
        current,
        start,
        end: point,
    }
}

pub(super) fn answer_json(answer: &Answer) -> String {
    let items: Vec<String> = answer
        .items
        .iter()
        .map(|item| {
            crate::json::object(&[
                ("value", Some(crate::json::string(&item.value))),
                ("kind", Some(crate::json::string(item.kind))),
                ("description", Some(crate::json::string(&item.description))),
            ])
        })
        .collect();
    format!(
        "{{\"start\": {}, \"end\": {}, \"items\": [{}]}}\n",
        answer.start,
        answer.end,
        items.join(", ")
    )
}
