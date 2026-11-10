use super::super::headers::RequestHeaders;
use super::super::method::Version;
use super::super::request::{content_length, is_chunked, ParseError};
use super::super::MAX_HEADERS;

/// A borrowing view of a response's head plus its body slice. Used by the
/// [`fetch`](crate::fetch) client so the body is never copied out of the arena.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseView<'a> {
    pub version: Version,
    pub status: u16,
    pub reason: &'a str,
    pub headers: RequestHeaders<'a>,
    pub body: &'a [u8],
    /// Raw `transfer-encoding: chunked` bytes in `body`; the caller decodes them.
    pub chunked: bool,
}

/// Parse one response from the front of `buf`, borrowing from it.
///
/// When the response has no `Content-Length`, the body runs until the
/// connection closes; set `eof` once the peer has closed. Returns `Ok(None)`
/// while more bytes are needed.
pub fn parse_response(
    buf: &[u8],
    eof: bool,
) -> Result<Option<(ResponseView<'_>, usize)>, ParseError> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut parsed = httparse::Response::new(&mut headers);
    let header_len = match parsed
        .parse(buf)
        .map_err(|e| ParseError::Malformed(e.to_string()))?
    {
        httparse::Status::Complete(n) => n,
        httparse::Status::Partial => return Ok(None),
    };

    let status = parsed.code.unwrap_or(0);
    let reason = parsed.reason.unwrap_or("");
    let version = Version::from_httparse(parsed.version);
    let mut hs = RequestHeaders::with_capacity(parsed.headers.len());
    for h in parsed.headers {
        hs.push(h.name, h.value);
    }

    let chunked = is_chunked(&hs);
    let (body, total) = if chunked {
        // Chunk framing decides where the body ends, not a header: hand the caller every byte we have and let it
        // decode. `eof` is not required, because a complete body arrives before the connection closes.
        (&buf[header_len..], buf.len())
    } else {
        match content_length(&hs)? {
            Some(len) => {
                if buf.len() < header_len + len {
                    if eof {
                        (&buf[header_len..], buf.len())
                    } else {
                        return Ok(None);
                    }
                } else {
                    (&buf[header_len..header_len + len], header_len + len)
                }
            }
            None => {
                if !eof {
                    return Ok(None);
                }
                (&buf[header_len..], buf.len())
            }
        }
    };

    let view = ResponseView {
        version,
        status,
        reason,
        headers: hs,
        body,
        chunked,
    };
    Ok(Some((view, total)))
}
