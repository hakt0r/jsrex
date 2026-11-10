use std::collections::VecDeque;

use rt_net_common::http::ParseError;

/// The most request-body bytes buffered for one stream before the connection
/// stops reading.
pub const MAX_REQUEST_BUFFER: usize = 256 * 1024;

/// The largest chunk returned by one pull.
pub const PULL_LIMIT: usize = 64 * 1024;

const MAX_CHUNK_LINE: usize = 4 * 1024;
const MAX_TRAILER_BYTES: usize = 64 * 1024;

/// A parsed request head, for the streaming path. Buffered requests still go
/// through [`parse_request`](crate::parse_request); this only needs the framing
/// fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestHead {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub keep_alive: bool,
    pub content_length: Option<usize>,
    pub chunked: bool,
    pub head_len: usize,
}

#[derive(Clone, Copy)]
pub enum ChunkPhase {
    Size,
    Data,
    DataCrlf,
    Trailers,
}

/// An HTTP/1.1 body decoder that emits bytes as they arrive.
pub enum H1Body {
    Length {
        id: u32,
        remaining: usize,
    },
    Chunked {
        id: u32,
        phase: ChunkPhase,
        left: usize,
    },
}

impl H1Body {
    pub fn from_head(id: u32, head: &RequestHead) -> Option<Self> {
        if head.chunked {
            return Some(Self::Chunked {
                id,
                phase: ChunkPhase::Size,
                left: 0,
            });
        }
        match head.content_length.unwrap_or(0) {
            0 => None,
            remaining => Some(Self::Length { id, remaining }),
        }
    }

    pub fn id(&self) -> u32 {
        match self {
            Self::Length { id, .. } | Self::Chunked { id, .. } => *id,
        }
    }

    /// Consume as much of `buf` as forms complete body bytes. Returns the bytes
    /// consumed and whether the body is complete.
    pub fn feed(
        &mut self,
        buf: &[u8],
        out: &mut Vec<Vec<u8>>,
    ) -> Result<(usize, bool), ParseError> {
        match self {
            Self::Length { remaining, .. } => {
                let take = (*remaining).min(buf.len());
                push_split(out, &buf[..take]);
                *remaining -= take;
                Ok((take, *remaining == 0))
            }
            Self::Chunked { phase, left, .. } => feed_chunked(buf, phase, left, out),
        }
    }
}

/// A request body waiting to be pulled by its consumer.
pub struct ReqStream {
    pub conn: u64,
    pub chunks: VecDeque<Vec<u8>>,
    pub buffered: usize,
    pub done: bool,
}

impl ReqStream {
    pub fn new(conn: u64) -> Self {
        Self {
            conn,
            chunks: VecDeque::new(),
            buffered: 0,
            done: false,
        }
    }

    /// Append decoded body bytes.
    pub fn push(&mut self, chunks: Vec<Vec<u8>>, done: bool) {
        self.buffered += chunks.iter().map(Vec::len).sum::<usize>();
        self.chunks.extend(chunks);
        self.done |= done;
    }

    /// Take the next bounded body slice and whether the stream is now complete.
    pub fn pull(&mut self) -> (Vec<Vec<u8>>, bool) {
        let mut chunks = Vec::new();
        let mut total = 0usize;
        while let Some(chunk) = self.chunks.pop_front() {
            if total > 0 && total + chunk.len() > PULL_LIMIT {
                self.chunks.push_front(chunk);
                break;
            }
            total += chunk.len();
            self.buffered = self.buffered.saturating_sub(chunk.len());
            chunks.push(chunk);
            if total >= PULL_LIMIT {
                break;
            }
        }
        (chunks, self.done && self.chunks.is_empty())
    }
}

/// Parse a request head from the front of `buf`. `Ok(None)` means more bytes
/// are needed; malformed framing is an error.
pub fn parse_request_head(buf: &[u8]) -> Result<Option<RequestHead>, ParseError> {
    let Some(end) = find_head_end(buf) else {
        return Ok(None);
    };
    let head = &buf[..end];
    let mut lines = head
        .split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    let Some(request_line) = lines.next() else {
        return Err(malformed("empty request"));
    };
    let mut parts = request_line.split(|&b| b == b' ');
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let version = parts.next().unwrap_or_default();
    if method.is_empty() || target.is_empty() || version.is_empty() {
        return Err(malformed("malformed request line"));
    }

    let mut headers = Vec::new();
    let mut content_length = None;
    let mut chunked = false;
    let mut connection = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            return Err(malformed("malformed header line"));
        };
        let name = std::str::from_utf8(&line[..colon])
            .map_err(|_| malformed("header name is not ASCII"))?;
        let value = String::from_utf8_lossy(line[colon + 1..].trim_ascii()).into_owned();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => {
                let parsed = value
                    .parse::<usize>()
                    .map_err(|_| malformed("bad content-length"))?;
                if content_length.is_some_and(|existing| existing != parsed) {
                    return Err(malformed("conflicting content-length headers"));
                }
                content_length = Some(parsed);
            }
            "transfer-encoding" => {
                chunked |= value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("chunked"));
            }
            "connection" => connection = Some(value.to_ascii_lowercase()),
            _ => {}
        }
        headers.push((name.to_string(), value));
    }
    if chunked && content_length.is_some() {
        return Err(malformed(
            "request has both transfer-encoding: chunked and content-length",
        ));
    }

    let http11 = version == b"HTTP/1.1";
    let keep_alive = if http11 {
        !matches!(connection.as_deref(), Some("close"))
    } else {
        matches!(connection.as_deref(), Some("keep-alive"))
    };
    Ok(Some(RequestHead {
        method: String::from_utf8_lossy(method).into_owned(),
        target: String::from_utf8_lossy(target).into_owned(),
        headers,
        keep_alive,
        content_length,
        chunked,
        head_len: end,
    }))
}

fn feed_chunked(
    buf: &[u8],
    phase: &mut ChunkPhase,
    left: &mut usize,
    out: &mut Vec<Vec<u8>>,
) -> Result<(usize, bool), ParseError> {
    let mut pos = 0usize;
    loop {
        match phase {
            ChunkPhase::Size => {
                let Some(end) = find_crlf(&buf[pos..]) else {
                    return too_long_or_partial(buf.len() - pos, pos);
                };
                let size = parse_size(&buf[pos..pos + end])?;
                pos += end + 2;
                if size == 0 {
                    *phase = ChunkPhase::Trailers;
                } else {
                    *left = size;
                    *phase = ChunkPhase::Data;
                }
            }
            ChunkPhase::Data => {
                if pos == buf.len() {
                    return Ok((pos, false));
                }
                let take = (*left).min(buf.len() - pos);
                push_split(out, &buf[pos..pos + take]);
                pos += take;
                *left -= take;
                if *left == 0 {
                    *phase = ChunkPhase::DataCrlf;
                }
            }
            ChunkPhase::DataCrlf => {
                if buf.len() - pos < 2 {
                    return Ok((pos, false));
                }
                if &buf[pos..pos + 2] != b"\r\n" {
                    return Err(malformed("chunk data is not followed by CRLF"));
                }
                pos += 2;
                *phase = ChunkPhase::Size;
            }
            ChunkPhase::Trailers => {
                let Some(end) = find_crlf(&buf[pos..]) else {
                    return trailer_too_long_or_partial(buf.len() - pos, pos);
                };
                let line = &buf[pos..pos + end];
                pos += end + 2;
                if line.is_empty() {
                    return Ok((pos, true));
                }
                if !is_header_line(line) {
                    return Err(malformed("malformed trailer header"));
                }
                if pos > MAX_TRAILER_BYTES {
                    return Err(malformed("trailer section is too large"));
                }
            }
        }
        if pos >= buf.len() {
            return Ok((pos, false));
        }
    }
}

fn too_long_or_partial(pending: usize, pos: usize) -> Result<(usize, bool), ParseError> {
    if pending > MAX_CHUNK_LINE {
        return Err(malformed("chunk line is too long"));
    }
    Ok((pos, false))
}

fn trailer_too_long_or_partial(pending: usize, pos: usize) -> Result<(usize, bool), ParseError> {
    if pending > MAX_TRAILER_BYTES {
        return Err(malformed("trailer section is too large"));
    }
    Ok((pos, false))
}

fn parse_size(line: &[u8]) -> Result<usize, ParseError> {
    let digits = line.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    if digits == 0 {
        return Err(malformed("chunk size has no hex digits"));
    }
    let text =
        std::str::from_utf8(&line[..digits]).map_err(|_| malformed("chunk size is not ASCII"))?;
    let size = usize::from_str_radix(text, 16).map_err(|_| malformed("chunk size is invalid"))?;
    let rest = line[digits..].trim_ascii();
    if !rest.is_empty() && rest[0] != b';' {
        return Err(malformed("malformed chunk extension"));
    }
    Ok(size)
}

fn is_header_line(line: &[u8]) -> bool {
    match line.iter().position(|&b| b == b':') {
        Some(0) | None => false,
        Some(colon) => !line[..colon].iter().any(|b| b.is_ascii_whitespace()),
    }
}

fn push_split(out: &mut Vec<Vec<u8>>, bytes: &[u8]) {
    for part in bytes.chunks(PULL_LIMIT) {
        out.push(part.to_vec());
    }
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}

fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

fn malformed(message: &str) -> ParseError {
    ParseError::Malformed(message.to_string())
}
