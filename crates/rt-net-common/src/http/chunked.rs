use super::request::ParseError;

/// Largest decoded chunked request body, across all chunks.
pub const MAX_CHUNKED_BODY: usize = 8 * 1024 * 1024;

const MAX_CHUNK_LINE: usize = 4 * 1024;
const MAX_TRAILER_BYTES: usize = 64 * 1024;

/// Decode a complete chunked body from `buf`, which starts just after the
/// request head. Returns the decoded bytes and the framed byte count, or
/// `None` while more input is needed.
pub(super) fn decode(buf: &[u8]) -> Result<Option<(Vec<u8>, usize)>, ParseError> {
    let mut body = Vec::new();
    let mut pos = 0;
    loop {
        let Some((line, next)) = read_line(buf, pos)? else {
            return Ok(None);
        };
        let size = parse_size(line)?;
        pos = next;
        if size == 0 {
            let Some(end) = read_trailers(buf, pos)? else {
                return Ok(None);
            };
            return Ok(Some((body, end)));
        }
        if body.len().saturating_add(size) > MAX_CHUNKED_BODY {
            return Err(malformed("chunked body exceeds the size limit"));
        }
        let Some(end) = pos.checked_add(size) else {
            return Err(malformed("chunk size overflows the address space"));
        };
        if buf.len() < end {
            return Ok(None);
        }
        body.extend_from_slice(&buf[pos..end]);
        pos = end;
        match check_crlf(buf, pos)? {
            Some(next) => pos = next,
            None => return Ok(None),
        }
    }
}

fn read_line(buf: &[u8], start: usize) -> Result<Option<(&[u8], usize)>, ParseError> {
    let rest = &buf[start..];
    let Some(end) = find_crlf(rest) else {
        return match rest.iter().position(|&b| b == b'\n') {
            Some(_) => Err(malformed("bare LF in chunk framing")),
            None if rest.len() > MAX_CHUNK_LINE => Err(malformed("chunk line is too long")),
            None => Ok(None),
        };
    };
    if end > MAX_CHUNK_LINE {
        return Err(malformed("chunk line is too long"));
    }
    Ok(Some((&rest[..end], start + end + 2)))
}

fn read_trailers(buf: &[u8], mut pos: usize) -> Result<Option<usize>, ParseError> {
    let start = pos;
    loop {
        if pos - start > MAX_TRAILER_BYTES {
            return Err(malformed("trailer section is too large"));
        }
        let Some((line, next)) = read_line(buf, pos)? else {
            return Ok(None);
        };
        if line.is_empty() {
            return Ok(Some(next));
        }
        if !is_header_line(line) {
            return Err(malformed("malformed trailer header"));
        }
        pos = next;
    }
}

fn parse_size(line: &[u8]) -> Result<usize, ParseError> {
    let digits = line.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    if digits == 0 {
        return Err(malformed("chunk size has no hex digits"));
    }
    let size = hex_size(&line[..digits])?;
    let rest = line[digits..].trim_ascii();
    if !rest.is_empty() && rest[0] != b';' {
        return Err(malformed("malformed chunk extension"));
    }
    Ok(size)
}

fn hex_size(digits: &[u8]) -> Result<usize, ParseError> {
    let text = std::str::from_utf8(digits).map_err(|_| malformed("chunk size is not ASCII"))?;
    usize::from_str_radix(text, 16).map_err(|_| malformed("chunk size is invalid"))
}

fn check_crlf(buf: &[u8], pos: usize) -> Result<Option<usize>, ParseError> {
    match buf.get(pos) {
        Some(b'\r') => {}
        Some(_) => return Err(malformed("chunk data is not followed by CRLF")),
        None => return Ok(None),
    }
    match buf.get(pos + 1) {
        Some(b'\n') => Ok(Some(pos + 2)),
        Some(_) => Err(malformed("chunk data is not followed by CRLF")),
        None => Ok(None),
    }
}

fn is_header_line(line: &[u8]) -> bool {
    match line.iter().position(|&b| b == b':') {
        Some(0) | None => false,
        Some(colon) => !line[..colon].iter().any(|b| b.is_ascii_whitespace()),
    }
}

fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

fn malformed(message: &str) -> ParseError {
    ParseError::Malformed(message.to_string())
}
