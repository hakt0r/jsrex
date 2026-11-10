use std::borrow::Cow;
use std::fmt;

use super::chunked;
use super::headers::{Headers, RequestHeaders};
use super::method::{Method, Version};
use super::MAX_HEADERS;

/// Why a message could not be parsed. `Ok(None)` from the `parse_*` functions
/// means "not yet complete"; a `ParseError` means the message is unusable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// The bytes are not a well-formed message.
    Malformed(String),
    /// Well-formed but using a feature this stage does not implement.
    Unsupported(&'static str),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Malformed(m) => write!(f, "malformed HTTP message: {m}"),
            ParseError::Unsupported(m) => write!(f, "unsupported HTTP feature: {m}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// An inbound HTTP/1.1 request, borrowing the buffer it was parsed from.
/// A chunked body is the one owned part: its framing is decoded eagerly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request<'a> {
    method: Method<'a>,
    target: &'a str,
    version: Version,
    headers: RequestHeaders<'a>,
    body: Cow<'a, [u8]>,
    head_len: usize,
    keep_alive: bool,
}

impl<'a> Request<'a> {
    pub fn method(&self) -> &Method<'a> {
        &self.method
    }

    /// The request-target as received (origin-form path, or an absolute URL for
    /// a client request).
    pub fn target(&self) -> &'a str {
        self.target
    }

    /// The path portion of the target (everything before `?`).
    pub fn path(&self) -> &'a str {
        match self.target.split_once('?') {
            Some((p, _)) => p,
            None => self.target,
        }
    }

    /// The query string (after `?`), if any.
    pub fn query(&self) -> Option<&'a str> {
        self.target.split_once('?').map(|(_, q)| q)
    }

    pub fn version(&self) -> Version {
        self.version
    }

    pub fn headers(&self) -> &RequestHeaders<'a> {
        &self.headers
    }

    /// The complete request body. Content-length bodies alias the parsed
    /// buffer; a decoded chunked body is owned by the request.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub fn body_str(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap_or("")
    }

    /// The body slice when it still aliases the parsed buffer, i.e. for a
    /// content-length body. `None` means the body was decoded (chunked).
    pub fn body_ref(&self) -> Option<&'a [u8]> {
        match &self.body {
            Cow::Borrowed(body) => Some(body),
            Cow::Owned(_) => None,
        }
    }

    /// The wire length of the request head (request line plus headers).
    pub fn head_len(&self) -> usize {
        self.head_len
    }

    /// Whether the connection should be kept open after this request.
    pub fn keep_alive(&self) -> bool {
        self.keep_alive
    }

    /// The one explicit, named copy: materialize the request into owned parts
    /// so it can outlive the receive buffer (off the hot path).
    pub fn to_owned(&self) -> OwnedRequest {
        let mut headers = Headers::with_capacity(self.headers.len());
        for (name, value) in self.headers.iter() {
            headers.append(name.to_string(), value.to_vec());
        }
        OwnedRequest {
            method: self.method.as_str().to_string(),
            target: self.target.to_string(),
            version: self.version,
            headers,
            body: self.body.to_vec(),
            keep_alive: self.keep_alive,
        }
    }
}

/// An owned request, produced by [`Request::to_owned`] when a request must
/// outlive the arena slice it was parsed from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedRequest {
    pub method: String,
    pub target: String,
    pub version: Version,
    pub headers: Headers,
    pub body: Vec<u8>,
    pub keep_alive: bool,
}

impl OwnedRequest {
    pub fn path(&self) -> &str {
        match self.target.split_once('?') {
            Some((p, _)) => p,
            None => &self.target,
        }
    }

    pub fn query(&self) -> Option<&str> {
        self.target.split_once('?').map(|(_, q)| q)
    }
}

/// Parse one request from the front of `buf`, borrowing from it.
///
/// Returns `Ok(None)` when `buf` holds only part of a message (call again with
/// more bytes), or `Ok(Some((request, consumed)))` when a whole request is
/// present. Header and content-length body slices alias `buf`; a chunked body
/// is decoded into `Request`'s owned buffer. `consumed` is the framed wire
/// length, so bytes after it belong to the next pipelined request.
pub fn parse_request(buf: &[u8]) -> Result<Option<(Request<'_>, usize)>, ParseError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut parsed = httparse::Request::new(&mut headers);
    let header_len = match parsed
        .parse(buf)
        .map_err(|e| ParseError::Malformed(e.to_string()))?
    {
        httparse::Status::Complete(n) => n,
        httparse::Status::Partial => return Ok(None),
    };

    let method = Method::from_bytes(parsed.method.unwrap_or("").as_bytes());
    let target = parsed.path.unwrap_or("");
    let version = Version::from_httparse(parsed.version);
    let mut hs = RequestHeaders::with_capacity(parsed.headers.len());
    for h in parsed.headers {
        hs.push(h.name, h.value);
    }

    let length = content_length(&hs)?;
    let chunked = is_chunked(&hs);
    if chunked && length.is_some() {
        return Err(ParseError::Malformed(
            "request has both transfer-encoding: chunked and content-length".to_string(),
        ));
    }
    let Some((body, body_used)) = request_body(&buf[header_len..], length, chunked)? else {
        return Ok(None);
    };

    let request = Request {
        method,
        target,
        version,
        keep_alive: compute_keep_alive(version, &hs),
        headers: hs,
        body,
        head_len: header_len,
    };
    Ok(Some((request, header_len + body_used)))
}

fn request_body<'a>(
    rest: &'a [u8],
    length: Option<usize>,
    chunked: bool,
) -> Result<Option<(Cow<'a, [u8]>, usize)>, ParseError> {
    if chunked {
        let Some((body, used)) = chunked::decode(rest)? else {
            return Ok(None);
        };
        return Ok(Some((Cow::Owned(body), used)));
    }
    let length = length.unwrap_or(0);
    if rest.len() < length {
        return Ok(None);
    }
    Ok(Some((Cow::Borrowed(&rest[..length]), length)))
}

pub(super) fn is_chunked(headers: &RequestHeaders<'_>) -> bool {
    headers
        .get_all("transfer-encoding")
        .flat_map(|value| value.split(|&b| b == b','))
        .any(|token| token.trim_ascii().eq_ignore_ascii_case(b"chunked"))
}

pub(super) fn content_length<'a>(
    headers: &RequestHeaders<'a>,
) -> Result<Option<usize>, ParseError> {
    match headers.get_str("content-length") {
        Some(v) => v
            .trim()
            .parse::<usize>()
            .map(Some)
            .map_err(|_| ParseError::Malformed(format!("bad content-length: {v:?}"))),
        None => Ok(None),
    }
}

fn compute_keep_alive(version: Version, headers: &RequestHeaders<'_>) -> bool {
    let conn = headers
        .get_str("connection")
        .map(|s| s.to_ascii_lowercase());
    match version {
        Version::Http11 => !matches!(conn.as_deref(), Some("close")),
        Version::Http10 => matches!(conn.as_deref(), Some("keep-alive")),
    }
}
