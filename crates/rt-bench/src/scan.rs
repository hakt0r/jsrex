//! Allocation-free response framing for the load client: count complete HTTP/1.1
//! responses (headers + `Content-Length` body) in a byte buffer.

/// Count complete responses at the front of `buf`; return `(count, consumed)`.
pub(crate) fn scan(buf: &[u8]) -> (u64, usize) {
    let mut pos = 0usize;
    let mut n = 0u64;
    loop {
        let hay = &buf[pos..];
        let Some(he) = find(hay, b"\r\n\r\n") else {
            break;
        };
        let total = he + 4 + content_length(&hay[..he]);
        if hay.len() < total {
            break;
        }
        pos += total;
        n += 1;
    }
    (n, pos)
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// `Content-Length` (case-insensitive) out of a header block; `0` if absent.
fn content_length(head: &[u8]) -> usize {
    let mut i = 0;
    while i < head.len() {
        let end = find(&head[i..], b"\r\n")
            .map(|p| i + p)
            .unwrap_or(head.len());
        let line = &head[i..end];
        if let Some(colon) = line.iter().position(|&b| b == b':') {
            if trim(&line[..colon]).eq_ignore_ascii_case(b"content-length") {
                return parse_usize(trim(&line[colon + 1..]));
            }
        }
        i = end + 2;
    }
    0
}

fn trim(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(start, |p| p + 1);
    &bytes[start..end]
}

fn parse_usize(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .fold(0usize, |acc, &b| acc * 10 + (b - b'0') as usize)
}
