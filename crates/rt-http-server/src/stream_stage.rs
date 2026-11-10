use rt_net::ParseError;

use super::consume::{stable_head, RawHead};
use super::stream::{malformed, ChunkPhase, H1Body, RequestHead};
use super::types::BodySource;
use super::{Conn, Server};

const MAX_CHUNK_LINE: usize = 4 * 1024;
const MAX_TRAILER_BYTES: usize = 64 * 1024;

/// Stage a streaming HTTP/1.1 request: the head is dispatched immediately, and
/// the body is decoded by `conn.req_body`. `raw` names the head in a receive
/// arena when the caller has it there; the JS `Request` then parses it lazily.
pub(crate) fn stage_h1(
    server: &mut Server,
    conn: &mut Conn,
    head: RequestHead,
    raw: Option<RawHead<'_>>,
    report: &mut super::TickReport,
) -> u32 {
    let hint = head.content_length.unwrap_or(0).min(1024 * 1024);
    server.request_rx_for_body(conn, head.content_length.unwrap_or(0));
    let id = server.open_request_stream(conn.id, None, hint);
    let body = H1Body::from_head(id, &head);
    let is_head = head.method.eq_ignore_ascii_case("HEAD");
    let raw_head = raw.map(|raw| stable_head(server, conn, raw));
    let (raw_head, head_slot) = match raw_head {
        Some((head, slot)) => (Some(head), slot),
        None => (None, None),
    };
    let (url, method, headers) = if raw_head.is_some() {
        (String::new(), String::new(), Vec::new())
    } else {
        (head.target, head.method, head.headers)
    };
    let staged = super::StagedRequest {
        conn: conn.id,
        raw_head,
        head_len: raw_head.map_or(0, |head| head.len),
        head_slot,
        url,
        method,
        headers,
        is_head,
        trailers: Vec::new(),
        body: BodySource::Empty,
        body_stream: Some(id),
        keep_alive: head.keep_alive,
        h2: false,
        lease: None,
    };
    conn.req_body = body;
    conn.requests += 1;
    report.requests += 1;
    server.pending.push(staged);
    server.pending_conns.push(conn.id);
    server.pending_stream.push(None);
    id
}

pub(crate) fn feed_chunked(
    buf: &[u8],
    phase: &mut ChunkPhase,
    left: &mut usize,
    out: &mut Vec<u8>,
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
                out.extend_from_slice(&buf[pos..pos + take]);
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

fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

