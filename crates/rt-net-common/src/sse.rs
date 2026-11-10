//! Server-Sent Events: the bridge from a signal/source to `text/event-stream`.
//!
//! An [`SseSource`] names a native cell. A [`Response::sse`](crate::Response::sse)
//! built from one upgrades the connection to an event stream; on each
//! [`Server::tick`](crate::Server::tick) the server reads the cell and, if its
//! value moved, writes a [`ServerSentEvent`] frame **directly into the send
//! arena** (no intermediate `Vec`). That read happens during the same drain that
//! produces the tick's batch, so SSE rides the batch rule rather than a
//! per-event callback.

use rt_signals::CellId;

/// A broadcast source of Server-Sent Events, backed by a signal cell.
///
/// The cell should hold a `String` payload. The server reads its current value
/// each tick and emits a frame to every subscribed connection when the value
/// changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SseSource {
    cell: CellId,
}

impl SseSource {
    pub const fn new(cell: CellId) -> Self {
        Self { cell }
    }

    pub const fn cell(self) -> CellId {
        self.cell
    }
}

/// A single Server-Sent Event frame.
///
/// Wire format (WHATWG HTML SSE):
///
/// ```text
/// event: <name>
/// id: <id>
/// retry: <ms>
/// data: <line>
/// data: <line>
/// <blank line>
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerSentEvent {
    /// The `data` payload. Newlines are split into multiple `data:` lines.
    pub data: String,
    /// Optional `event` name (defaults to `message` on the client).
    pub event: Option<String>,
    /// Optional `id`, used by the client's reconnect `Last-Event-ID`.
    pub id: Option<String>,
    /// Optional reconnection time in milliseconds.
    pub retry: Option<u64>,
}

impl ServerSentEvent {
    /// A `data`-only event.
    pub fn new(data: impl Into<String>) -> Self {
        Self {
            data: data.into(),
            ..Self::default()
        }
    }

    pub fn event(mut self, name: impl Into<String>) -> Self {
        self.event = Some(name.into());
        self
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn retry(mut self, millis: u64) -> Self {
        self.retry = Some(millis);
        self
    }

    /// The exact number of bytes [`write_to`](Self::write_to) will write.
    pub fn encoded_len(&self) -> usize {
        let mut n = 0;
        if let Some(event) = &self.event {
            n += "event: ".len() + event.len() + 1;
        }
        if let Some(id) = &self.id {
            n += "id: ".len() + id.len() + 1;
        }
        if let Some(retry) = self.retry {
            n += "retry: ".len() + retry.to_string().len() + 1;
        }
        for line in self.data.split('\n') {
            n += "data: ".len() + line.len() + 1;
        }
        n + 1 // terminating blank line
    }

    /// Write the frame in wire format into `out`, returning bytes written.
    /// `out` must be at least [`encoded_len`](Self::encoded_len) bytes.
    pub fn write_to(&self, out: &mut [u8]) -> usize {
        let mut w = FrameWriter { buf: out, pos: 0 };
        if let Some(event) = &self.event {
            w.put(b"event: ");
            w.put(event.as_bytes());
            w.put(b"\n");
        }
        if let Some(id) = &self.id {
            w.put(b"id: ");
            w.put(id.as_bytes());
            w.put(b"\n");
        }
        if let Some(retry) = self.retry {
            w.put(b"retry: ");
            w.put(retry.to_string().as_bytes());
            w.put(b"\n");
        }
        for line in self.data.split('\n') {
            w.put(b"data: ");
            w.put(line.as_bytes());
            w.put(b"\n");
        }
        w.put(b"\n");
        w.pos
    }

    /// The frame as a fresh byte vector (tests and small clients only).
    pub fn to_wire(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.encoded_len()];
        let n = self.write_to(&mut out);
        out.truncate(n);
        out
    }
}

/// A bounded cursor over a caller-provided slice.
struct FrameWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl FrameWriter<'_> {
    fn put(&mut self, bytes: &[u8]) {
        let end = (self.pos + bytes.len()).min(self.buf.len());
        let n = end - self.pos;
        self.buf[self.pos..end].copy_from_slice(&bytes[..n]);
        self.pos = end;
    }
}
