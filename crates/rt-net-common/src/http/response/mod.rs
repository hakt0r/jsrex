use crate::sse::SseSource;

use super::headers::Headers;
use super::method::Version;

mod cursor;
mod parse;
mod reason;

pub use self::cursor::Cursor;
pub use self::parse::{parse_response, ResponseView};
pub use self::reason::reason_phrase;

/// An outbound HTTP/1.1 response. The body is owned by the producer; it is
/// serialized directly into a destination slice by [`Response::write_to`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    version: Version,
    status: u16,
    reason: String,
    headers: Headers,
    body: Vec<u8>,
    keep_alive: bool,
    sse: Option<SseSource>,
    websocket: bool,
}

impl Response {
    /// A response with the given status and default reason phrase.
    pub fn new(status: u16) -> Self {
        Self {
            version: Version::Http11,
            status,
            reason: reason_phrase(status).to_string(),
            headers: Headers::new(),
            body: Vec::new(),
            keep_alive: true,
            sse: None,
            websocket: false,
        }
    }

    /// A `200 OK` with a body and a `text/plain; charset=utf-8` content type.
    pub fn text(body: impl Into<Vec<u8>>) -> Self {
        let mut r = Self::new(200);
        r.headers
            .insert("content-type", "text/plain; charset=utf-8");
        r.body = body.into();
        r
    }

    /// A `200 OK` with a UTF-8 `application/json` body.
    pub fn json(body: impl Into<Vec<u8>>) -> Self {
        let mut r = Self::new(200);
        r.headers
            .insert("content-type", "application/json; charset=utf-8");
        r.body = body.into();
        r
    }

    /// A response with an explicit status and body.
    pub fn with_body(status: u16, body: impl Into<Vec<u8>>) -> Self {
        let mut r = Self::new(status);
        r.body = body.into();
        r
    }

    /// `404 Not Found`.
    pub fn not_found() -> Self {
        let mut r = Self::new(404);
        r.keep_alive = false;
        r
    }

    /// `400 Bad Request`.
    pub fn bad_request() -> Self {
        let mut r = Self::new(400);
        r.keep_alive = false;
        r
    }

    /// `500 Internal Server Error`.
    pub fn internal_error() -> Self {
        let mut r = Self::new(500);
        r.keep_alive = false;
        r
    }

    /// A `101 Switching Protocols` marker for a WebSocket upgrade. The server
    /// fills in the `Sec-WebSocket-Accept` (see
    /// [`accept_headers`](crate::ws::accept_headers)) once it has validated the
    /// request, then switches the connection to frame I/O.
    pub fn websocket() -> Self {
        let mut r = Self::new(101);
        r.websocket = true;
        r.headers.insert("upgrade", "websocket");
        r.headers.insert("connection", "Upgrade");
        r
    }

    /// Whether this response accepts a WebSocket upgrade.
    pub fn is_websocket(&self) -> bool {
        self.websocket
    }

    /// Upgrade the connection to a `text/event-stream` fed by `source`.
    pub fn sse(source: SseSource) -> Self {
        let mut r = Self::new(200);
        r.headers.insert("content-type", "text/event-stream");
        r.headers.insert("cache-control", "no-cache");
        r.headers.insert("connection", "keep-alive");
        r.sse = Some(source);
        r
    }

    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    pub fn set_status(&mut self, status: u16) {
        self.status = status;
        self.reason = reason_phrase(status).to_string();
    }

    pub fn version(&self) -> Version {
        self.version
    }

    pub fn headers(&self) -> &Headers {
        &self.headers
    }

    pub fn headers_mut(&mut self) -> &mut Headers {
        &mut self.headers
    }

    /// Set (replacing) a header.
    pub fn header(&mut self, name: impl Into<String>, value: impl Into<Vec<u8>>) -> &mut Self {
        self.headers.insert(name, value);
        self
    }

    pub fn body(&self) -> &[u8] {
        &self.body
    }

    pub fn set_body(&mut self, body: impl Into<Vec<u8>>) {
        self.body = body.into();
    }

    pub fn keep_alive(&self) -> bool {
        self.keep_alive
    }

    pub fn set_keep_alive(&mut self, keep_alive: bool) {
        self.keep_alive = keep_alive;
    }

    /// The SSE source this response streams, if it is an event stream.
    pub fn sse_source(&self) -> Option<SseSource> {
        self.sse
    }

    /// The exact number of bytes [`write_to`](Self::write_to) will write.
    ///
    /// Callers use this to reserve an arena slot before serializing in place.
    pub fn encoded_len(&self) -> usize {
        let mut n = self.version.as_str().len() + 1 + uint_len(self.status as u64);
        if !self.reason.is_empty() {
            n += 1 + self.reason.len();
        }
        n += 2; // CRLF
        for (name, value) in self.headers.iter() {
            n += name.len() + 2 + value.len() + 2;
        }
        if !self.websocket
            && self.sse.is_none()
            && self.status >= 200
            && !self.headers.contains("content-length")
            && !self.headers.contains("transfer-encoding")
        {
            n += "content-length: ".len() + uint_len(self.body.len() as u64) + 2;
        }
        if !self.headers.contains("connection") {
            n += if self.keep_alive {
                "connection: keep-alive\r\n".len()
            } else {
                "connection: close\r\n".len()
            };
        }
        n += 2 + self.body.len();
        n
    }

    /// Serialize directly into `out`, returning the number of bytes written.
    ///
    /// `out` must be at least [`encoded_len`](Self::encoded_len) bytes; the
    /// caller passes an arena slot, so no intermediate buffer is allocated.
    pub fn write_to(&self, out: &mut [u8]) -> usize {
        let mut w = Cursor::new(out);
        w.put(self.version.as_str().as_bytes());
        w.put(b" ");
        w.put_uint(self.status as u64);
        if !self.reason.is_empty() {
            w.put(b" ");
            w.put(self.reason.as_bytes());
        }
        w.put(b"\r\n");

        for (name, value) in self.headers.iter() {
            w.put(name.as_bytes());
            w.put(b": ");
            w.put(value);
            w.put(b"\r\n");
        }

        if !self.websocket
            && self.sse.is_none()
            && self.status >= 200
            && !self.headers.contains("content-length")
            && !self.headers.contains("transfer-encoding")
        {
            w.put(b"content-length: ");
            w.put_uint(self.body.len() as u64);
            w.put(b"\r\n");
        }
        if !self.headers.contains("connection") {
            w.put(if self.keep_alive {
                b"connection: keep-alive\r\n".as_slice()
            } else {
                b"connection: close\r\n".as_slice()
            });
        }

        w.put(b"\r\n");
        w.put(&self.body);
        w.len()
    }

    /// Serialize into a fresh `Vec` (tests and small clients only).
    pub fn to_vec(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.encoded_len()];
        let n = self.write_to(&mut out);
        out.truncate(n);
        out
    }
}

fn uint_len(mut n: u64) -> usize {
    let mut len = 1;
    while n >= 10 {
        n /= 10;
        len += 1;
    }
    len
}
