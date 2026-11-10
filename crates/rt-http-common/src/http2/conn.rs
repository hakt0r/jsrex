//! The in-house HTTP/2 server connection (replaces the `h2` crate on the server
//! side; ADR-0001 kept `rustls`, HPACK is `httlib-hpack`). It is a synchronous
//! state machine driven once per tick by the reactor, not a `Future`:
//!
//! * `feed` parses DATA/HEADERS/control frames straight out of the plaintext
//!   arena slot — a DATA payload becomes a `Body::Range` into the slot, so the
//!   staged request body is zero-copy exactly like HTTP/1.1.
//! * `send_response` / `send_frame_all` enqueue HEADERS/DATA frames into `out`,
//!   which the tick loop writes to rustls (or straight to the socket for h2c).

use std::collections::{BTreeMap, BTreeSet};
use std::io;

use super::flow::Window;
use super::frame;
use super::hpack;
use super::settings::{self, Settings};
use super::stream::{ReadyRequest, RequestEvent, Stream};

/// The cleartext HTTP/2 connection preface (RFC 9113 §3.4).
const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// Cap on a stitched partial frame. A peer must never send a frame larger than
/// our advertised `MAX_FRAME_SIZE` (16 KiB); this only guards a broken peer.
const MAX_INBUF: usize = 128 * 1024;

pub struct H2Server {
    pub decoder: hpack::Decoder,
    pub encoder: hpack::Encoder,
    pub preface: usize,
    pub peer: Settings,
    pub inbuf: Vec<u8>,
    pub header_block: Vec<u8>,
    pub decoded: Vec<(Vec<u8>, Vec<u8>)>,
    pub continuation: Option<u32>,
    pub continuation_end: bool,
    pub streams: BTreeMap<u32, Stream>,
    pub sessions: BTreeSet<u32>,
    pub ready: Vec<ReadyRequest>,
    pub events: Vec<RequestEvent>,
    pub out: Vec<u8>,
    pub head_cache: Option<HeadCache>,
    pub conn_send: Window,
    pub last_stream_id: u32,
    pub goaway_sent: bool,
    pub closed: bool,
}

impl H2Server {
    /// `strip_preface` is `true` on the TLS path (the client preface is in the
    /// plaintext stream) and `false` for h2c, where the sniffer already consumed
    /// and validated it.
    pub fn new(strip_preface: bool) -> Self {
        let mut server = Self {
            decoder: hpack::Decoder::new(),
            encoder: hpack::Encoder::new(),
            preface: if strip_preface { PREFACE.len() } else { 0 },
            peer: Settings::default(),
            inbuf: Vec::new(),
            header_block: Vec::new(),
            decoded: Vec::new(),
            continuation: None,
            continuation_end: false,
            streams: BTreeMap::new(),
            sessions: BTreeSet::new(),
            ready: Vec::new(),
            events: Vec::new(),
            out: Vec::new(),
            head_cache: None,
            conn_send: Window::new(65_535),
            last_stream_id: 0,
            goaway_sent: false,
            closed: false,
        };
        // The server connection preface: a SETTINGS frame must be the first frame
        // the server sends.
        let payload = settings::max_concurrent_payload();
        frame::write_frame(frame::SETTINGS, 0, 0, &payload, &mut server.out);
        server
    }

    /// Emit one GOAWAY naming the highest peer stream this connection processed,
    /// then stop parsing. Graceful shutdown uses `NO_ERROR`; a fatal protocol
    /// error uses `PROTOCOL_ERROR`.
    pub fn goaway(&mut self, error_code: u32) {
        if self.goaway_sent {
            self.closed = true;
            return;
        }
        self.goaway_sent = true;
        frame::write_goaway(self.last_stream_id, error_code, &mut self.out);
        self.closed = true;
    }

    pub fn note_stream(&mut self, id: u32) {
        self.last_stream_id = self.last_stream_id.max(id);
    }

    pub fn refuse_stream(&mut self, id: u32) {
        frame::write_rst(id, frame::REFUSED_STREAM, &mut self.out);
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn take_ready(&mut self) -> Vec<ReadyRequest> {
        std::mem::take(&mut self.ready)
    }

    pub fn take_events(&mut self) -> Vec<RequestEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn take_out(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }

    /// Parse `bytes`. `arena` is `true` when the slice aliases the plaintext
    /// arena slot, so single-frame bodies can be staged as zero-copy ranges.
    pub fn feed(&mut self, bytes: &[u8], arena: bool) -> io::Result<()> {
        let skipped = self.strip_preface(bytes);
        let bytes = &bytes[skipped..];
        if bytes.is_empty() {
            return Ok(());
        }
        if self.inbuf.is_empty() {
            let used = self.parse(bytes, arena, skipped)?;
            if used < bytes.len() {
                self.inbuf = bytes[used..].to_vec();
            }
            self.flush_pending_heads();
            return Ok(());
        }
        let mut buf = std::mem::take(&mut self.inbuf);
        buf.extend_from_slice(bytes);
        if buf.len() > MAX_INBUF {
            return Err(proto("stitched frame too large"));
        }
        let used = self.parse(&buf, false, 0)?;
        self.inbuf = buf[used..].to_vec();
        self.flush_pending_heads();
        Ok(())
    }

    fn strip_preface(&mut self, bytes: &[u8]) -> usize {
        let n = self.preface.min(bytes.len());
        self.preface -= n;
        n
    }

    fn parse(&mut self, data: &[u8], arena: bool, base: usize) -> io::Result<usize> {
        let mut pos = 0;
        while data.len() - pos >= frame::HEADER_LEN {
            let Some(head) = frame::parse_header(&data[pos..]) else {
                break;
            };
            let total = frame::HEADER_LEN + head.len as usize;
            if data.len() - pos < total {
                break;
            }
            let payload = &data[pos + frame::HEADER_LEN..pos + total];
            self.dispatch(head, payload, base + pos, arena)?;
            pos += total;
            if self.closed {
                break;
            }
        }
        Ok(pos)
    }

    fn dispatch(
        &mut self,
        head: frame::Header,
        payload: &[u8],
        start: usize,
        arena: bool,
    ) -> io::Result<()> {
        match head.kind {
            frame::DATA => self.recv_data(head, payload, start, arena),
            frame::HEADERS => self.recv_headers(head, payload),
            frame::CONTINUATION => self.recv_continuation(head, payload),
            frame::SETTINGS => self.recv_settings(head, payload),
            frame::PING => self.recv_ping(head, payload),
            frame::WINDOW_UPDATE => self.recv_window(head, payload),
            frame::RST_STREAM => self.recv_reset(head),
            frame::GOAWAY => {
                self.closed = true;
                Ok(())
            }
            frame::PRIORITY => Ok(()),
            frame::PUSH_PROMISE => Err(proto("unexpected PUSH_PROMISE from client")),
            _ => Ok(()),
        }
    }

    fn recv_settings(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        if head.flags & frame::ACK != 0 {
            return Ok(());
        }
        if head.stream_id != 0 {
            return Err(proto("SETTINGS on a stream"));
        }
        let entries = settings::parse(payload)?;
        let delta = settings::apply(&mut self.peer, &entries)?;
        self.shift_windows(delta);
        self.write_settings_ack();
        Ok(())
    }

    fn recv_ping(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        if head.flags & frame::ACK != 0 {
            return Ok(());
        }
        if payload.len() != 8 {
            return Err(proto("PING payload must be 8 bytes"));
        }
        frame::write_frame(frame::PING, frame::ACK, 0, payload, &mut self.out);
        Ok(())
    }

    fn recv_window(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        let Some(inc) = frame::window_increment(payload) else {
            return Err(proto("malformed WINDOW_UPDATE"));
        };
        if inc == 0 {
            return Err(proto("zero WINDOW_UPDATE increment"));
        }
        if head.stream_id == 0 {
            self.conn_send.add(inc)?;
        } else if let Some(stream) = self.streams.get_mut(&head.stream_id) {
            stream.send_window.add(inc)?;
        }
        self.flush_stream(head.stream_id);
        Ok(())
    }

    fn recv_reset(&mut self, head: frame::Header) -> io::Result<()> {
        if self.streams.remove(&head.stream_id).is_some() {
            self.events
                .push(RequestEvent::Cancel { id: head.stream_id });
        }
        self.sessions.remove(&head.stream_id);
        Ok(())
    }

    fn shift_windows(&mut self, delta: i64) {
        if delta == 0 {
            return;
        }
        for stream in self.streams.values_mut() {
            stream.send_window.shift(delta);
        }
    }
}

/// The last response head encoded on this connection. Response headers repeat
/// on every request, and the encoder never touches the dynamic table, so the
/// same fields always produce the same block.
pub struct HeadCache {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub block: Vec<u8>,
}

pub fn proto(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-http h2: {msg}"))
}

#[cfg(test)]
mod tests {
    use super::super::stream::Body;
    use super::*;

    #[test]
    fn split_preface_keeps_zero_copy_body_aligned() {
        let mut server = H2Server::new(true);
        server.feed(&PREFACE[..6], true).expect("partial preface");

        let payload = b"split-preface-body";
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&PREFACE[6..]);
        frame::write_frame(frame::DATA, frame::END_STREAM, 1, payload, &mut buffer);

        server.streams.insert(
            1,
            Stream::new("POST".to_string(), "/".to_string(), Vec::new(), 65_535),
        );
        server.feed(&buffer, true).expect("data frame");

        let ready = server.take_ready();
        let request = ready.first().expect("staged request");
        match request.body {
            Body::Range { off, len } => {
                assert_eq!(off, PREFACE.len() - 6 + frame::HEADER_LEN, "payload offset");
                assert_eq!(&buffer[off..off + len], payload, "zero-copy body");
            }
            ref other => panic!("expected a zero-copy range, got {other:?}"),
        }
    }
}
