use std::collections::BTreeMap;

use rt_net::ParseError;

use super::stream_stage::feed_chunked;
use super::ConnId;

pub(crate) use super::stream_stage::stage_h1;

/// The most request-body bytes buffered for one stream before the connection
/// stops reading (HTTP/1.1) or stops acknowledging DATA (HTTP/2).
pub(crate) const MAX_REQUEST_BUFFER: usize = 256 * 1024;


/// A request body waiting to be read by JS. The bytes live in one buffer, so a
/// whole-body read moves them out with no concatenation.
pub(crate) struct ReqStream {
    pub(crate) conn: ConnId,
    pub(crate) h2: Option<u32>,
    pub(crate) body: Vec<u8>,
    /// First byte not yet handed to a streaming pull.
    pub(crate) read: usize,
    /// A whole-body read is waiting, so the transport must keep buffering
    /// instead of pausing at `MAX_REQUEST_BUFFER` for a consumer that will never
    /// pull a slice.
    pub(crate) wants_all: bool,
    pub(crate) done: bool,
    pub(crate) cancelled: bool,
}

impl ReqStream {
    pub(crate) fn buffered(&self) -> usize {
        self.body.len() - self.read
    }
}

/// A whole request body held in the server's body arena, for a zero-copy view
/// into V8 (no per-request V8-owned buffer).
///
/// The slot is released when the request is answered, or earlier when JS
/// releases the view; a view is therefore valid until the response is
/// submitted. A handler that wants to keep the bytes past that copies them.
#[derive(Debug, Clone, Copy)]
pub struct BodyView {
    pub arena: rt_ring::ArenaId,
    pub offset: u32,
    pub len: u32,
    /// The slot to return when JS releases the view.
    pub slot: u32,
}

/// A completed request body: inline bytes, or a view over arena memory.
pub enum RequestBody {
    Bytes(Vec<u8>),
    View(BodyView),
}

/// The body bytes available to one pull and whether the stream ended.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RequestPull {
    pub chunks: Vec<Vec<u8>>,
    pub done: bool,
    pub cancelled: bool,
}

/// How far a whole-body read has got: bytes buffered, and whether the body is
/// complete. `bytes` are taken separately, so the completed buffer can be moved
/// straight into a V8 ArrayBuffer.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RequestAllState {
    pub buffered: u64,
    pub done: bool,
    pub cancelled: bool,
}

/// A parsed request head, for the streaming path. Buffered requests still go
/// through [`rt_net::parse_request`]; this only needs the framing fields.
pub(crate) struct RequestHead {
    pub(crate) method: String,
    pub(crate) target: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) keep_alive: bool,
    pub(crate) content_length: Option<usize>,
    pub(crate) chunked: bool,
    pub(crate) head_len: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum ChunkPhase {
    Size,
    Data,
    DataCrlf,
    Trailers,
}

/// An HTTP/1.1 body decoder that emits bytes as they arrive.
pub(crate) enum H1Body {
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
    pub(crate) fn from_head(id: u32, head: &RequestHead) -> Option<Self> {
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

    pub(crate) fn id(&self) -> u32 {
        match self {
            Self::Length { id, .. } | Self::Chunked { id, .. } => *id,
        }
    }

    /// Consume as much of `buf` as forms complete body bytes. Returns the bytes
    /// consumed and whether the body is complete.
    pub(crate) fn feed(
        &mut self,
        buf: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(usize, bool), ParseError> {
        match self {
            Self::Length { remaining, .. } => {
                let take = (*remaining).min(buf.len());
                out.extend_from_slice(&buf[..take]);
                *remaining -= take;
                Ok((take, *remaining == 0))
            }
            Self::Chunked { phase, left, .. } => feed_chunked(buf, phase, left, out),
        }
    }
}

/// Parse a request head from the front of `buf`. `Ok(None)` means more bytes
/// are needed; malformed framing is an error.
pub(crate) fn parse_head(buf: &[u8]) -> Result<Option<RequestHead>, ParseError> {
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


fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}


pub(crate) fn malformed(message: &str) -> ParseError {
    ParseError::Malformed(message.to_string())
}

/// BTreeMap is the server's request-stream table type; kept here so the field
/// type in `mod.rs` stays a plain alias.
pub(crate) type RequestStreams = BTreeMap<u32, ReqStream>;
