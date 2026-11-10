use httparse;

use rt_net_common::http::{Headers, ParseError, Version};

const MAX_HEADERS: usize = 128;

/// How a response body is delimited on the wire.
pub enum BodyKind {
    /// Exactly `n` bytes follow the head (`content-length`).
    Length(usize),
    /// The body runs until the peer closes (no length, not chunked).
    Eof,
    /// `transfer-encoding: chunked`.
    Chunked,
}

/// A parsed response head plus the byte length of the head itself.
pub struct ParsedHead {
    pub status: u16,
    pub reason: String,
    pub version: Version,
    pub headers: Headers,
    pub kind: BodyKind,
    pub head_len: usize,
}

/// Parse a response head from the front of `buf`, borrowing header metadata only.
/// Returns `Ok(None)` while more bytes are needed.
pub fn parse_head(buf: &[u8]) -> Result<Option<ParsedHead>, ParseError> {
    let mut raw = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut parsed = httparse::Response::new(&mut raw);
    let head_len = match parsed
        .parse(buf)
        .map_err(|e| ParseError::Malformed(e.to_string()))?
    {
        httparse::Status::Complete(n) => n,
        httparse::Status::Partial => return Ok(None),
    };

    let status = parsed.code.unwrap_or(0);
    let reason = parsed.reason.unwrap_or("").to_string();
    let version = match parsed.version {
        Some(0) => Version::Http10,
        _ => Version::Http11,
    };
    let mut headers = Headers::new();
    let mut chunked = false;
    let mut content_length = None;
    for header in parsed.headers.iter() {
        if header.name.eq_ignore_ascii_case("transfer-encoding") {
            chunked |= String::from_utf8_lossy(header.value)
                .to_ascii_lowercase()
                .contains("chunked");
        } else if header.name.eq_ignore_ascii_case("content-length") {
            content_length = std::str::from_utf8(header.value)
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok());
        }
        headers.append(header.name.to_string(), header.value.to_vec());
    }

    let bodyless = status < 200 || status == 204 || status == 304;
    let kind = if chunked {
        BodyKind::Chunked
    } else if bodyless {
        BodyKind::Length(0)
    } else if let Some(n) = content_length {
        BodyKind::Length(n)
    } else {
        BodyKind::Eof
    };
    Ok(Some(ParsedHead {
        status,
        reason,
        version,
        headers,
        kind,
        head_len,
    }))
}
