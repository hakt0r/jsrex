//! Target → URI resolution for `open`.
//!
//! The XDG `OpenURI` portal takes a URI, not a path. `open("https://…")` is
//! already a URI; `open("./report.pdf")` must become a `file://` URI. This is
//! the pure, testable half — no bus, no filesystem access.

/// Resolve a CLI-style target to a URI: an existing URI passes through, a
/// filesystem path becomes a percent-encoded `file://` URI.
pub fn to_uri(target: &str) -> String {
    if is_uri(target) {
        return target.to_string();
    }
    format!("file://{}", encode_path(&absolute(target)))
}

/// Whether `target` already carries an RFC 3986 scheme.
fn is_uri(target: &str) -> bool {
    match target.split_once(':') {
        Some((scheme, _)) => is_scheme(scheme),
        None => false,
    }
}

/// An RFC 3986 scheme: `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`.
fn is_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Make a path absolute without touching the filesystem, so `to_uri` stays pure.
/// `std::path::absolute` is lexical; a failure (e.g. an empty path) falls back
/// to the input rather than panicking.
fn absolute(target: &str) -> String {
    match std::path::absolute(target) {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(_) => target.to_string(),
    }
}

/// Percent-encode for a URI path: keep unreserved characters and `/`, encode
/// the rest as `%XX`. Byte-wise, so non-ASCII UTF-8 is encoded correctly.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if is_unreserved(byte) || byte == b'/' {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(hex(byte >> 4));
            out.push(hex(byte & 0x0f));
        }
    }
    out
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn hex(nibble: u8) -> char {
    char::from(b"0123456789ABCDEF"[usize::from(nibble & 0x0f)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_pass_through_unchanged() {
        for url in [
            "https://example.com/a?b#c",
            "mailto:a@b.c",
            "file:///already",
        ] {
            assert_eq!(to_uri(url), url);
        }
    }

    #[test]
    fn absolute_paths_become_file_uris() {
        assert_eq!(to_uri("/tmp/report.pdf"), "file:///tmp/report.pdf");
    }

    #[test]
    fn special_bytes_are_percent_encoded() {
        assert_eq!(to_uri("/tmp/a b.txt"), "file:///tmp/a%20b.txt");
        assert_eq!(to_uri("/tmp/café"), "file:///tmp/caf%C3%A9");
    }

    #[test]
    fn relative_paths_are_made_absolute() {
        let uri = to_uri("report.pdf");
        assert!(uri.starts_with("file:///"), "{uri}");
        assert!(uri.ends_with("/report.pdf"), "{uri}");
    }

    #[test]
    fn a_path_with_a_colon_is_not_mistaken_for_a_scheme() {
        assert!(!is_uri("/tmp/a:b"));
        assert!(is_uri("https://x"));
        assert!(!is_uri("no-scheme"));
    }
}
