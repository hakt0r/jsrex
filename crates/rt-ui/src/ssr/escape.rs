//! HTML escaping for text content and attribute values.

/// Escape `s` for text content: `&`, `<` and `"` (as the JS path does).
pub fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_escaped(&mut out, s, false);
    out
}

/// Escape `s` for a double-quoted attribute value: `&`, `<`, `>` and `"`.
pub fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_escaped(&mut out, s, true);
    out
}

pub(super) fn push_escaped(out: &mut String, s: &str, attr: bool) {
    let mut start = 0;
    for (i, ch) in s.char_indices() {
        let replacement = match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' if attr => "&gt;",
            '"' => "&quot;",
            _ => continue,
        };
        out.push_str(&s[start..i]);
        out.push_str(replacement);
        start = i + ch.len_utf8();
    }
    out.push_str(&s[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_escaped_like_the_js_path() {
        // `&`, `<` and `"` escaped; `>` and `'` left as-is.
        assert_eq!(escape_text("a<b&c>d\"e'f"), "a&lt;b&amp;c>d&quot;e'f");
        assert_eq!(escape_attr("a<b&c>d\"e"), "a&lt;b&amp;c&gt;d&quot;e");
    }
}
