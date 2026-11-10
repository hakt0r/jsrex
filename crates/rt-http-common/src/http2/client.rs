//! The in-house HTTP/2 client connection (replaces the `h2` crate; ADR-0001).
//!
//! A synchronous state machine like [`H2Server`](super::conn::H2Server): `feed`
//! parses inbound plaintext frames and `take_out` yields the bytes to write. It
//! emits the connection preface and our SETTINGS once, then carries one request
//! at a time on a fresh odd stream id — which is what makes a connection
//! reusable across `fetch` calls. It decodes responses with the shared HPACK
//! codec and replenishes the peer's flow-control window as DATA is consumed.

use std::collections::VecDeque;
use std::io;

use super::conn::proto;
use super::flow::Window;
use super::frame;
use super::hpack;
use super::recv::{data_payload, header_fragment};
use super::settings::{self, Settings};
use super::status;
use super::H2_PREFACE;

mod response;
mod send;

use response::split_response;
pub use response::{H2Head, H2Request, H2Response};

/// First client-initiated stream id (RFC 9113 §5.1.1).
const FIRST_STREAM: u32 = 1;
/// Cap on a stitched partial frame from a broken peer.
const MAX_INBUF: usize = 128 * 1024;
/// RFC 9113 §6.9.2 initial flow-control window.
const INITIAL_WINDOW: i64 = 65_535;

/// One active exchange. Response state lives here so the connection fields
/// (HPACK, windows, parse buffers) survive across requests.
struct StreamState {
    id: u32,
    request: Option<H2Request>,
    sent: bool,
    send_window: Window,
    pending: Vec<u8>,
    pending_end: bool,
    status: u16,
    reason: String,
    headers: Vec<(String, String)>,
    head: Option<H2Head>,
    chunks: VecDeque<Vec<u8>>,
    body: Vec<u8>,
    body_done: bool,
    result: Option<io::Result<H2Response>>,
    streaming: bool,
}

impl StreamState {
    fn new(id: u32, request: H2Request, streaming: bool, initial_window: i64) -> Self {
        Self {
            id,
            request: Some(request),
            sent: false,
            send_window: Window::new(initial_window),
            pending: Vec::new(),
            pending_end: false,
            status: 0,
            reason: String::new(),
            headers: Vec::new(),
            head: None,
            chunks: VecDeque::new(),
            body: Vec::new(),
            body_done: false,
            result: None,
            streaming,
        }
    }
}

pub struct H2Client {
    decoder: hpack::Decoder,
    encoder: hpack::Encoder,
    peer: Settings,
    inbuf: Vec<u8>,
    header_block: Vec<u8>,
    continuation: Option<u32>,
    continuation_end: bool,
    ready: bool,
    next_stream: u32,
    active: Option<StreamState>,
    conn_send: Window,
    closed: bool,
    out: Vec<u8>,
}

impl H2Client {
    /// A fresh connection: emit the preface and our SETTINGS, but no request.
    pub fn new() -> Self {
        let mut client = Self {
            decoder: hpack::Decoder::new(),
            encoder: hpack::Encoder::new(),
            peer: Settings::default(),
            inbuf: Vec::new(),
            header_block: Vec::new(),
            continuation: None,
            continuation_end: false,
            ready: false,
            next_stream: FIRST_STREAM,
            active: None,
            conn_send: Window::new(INITIAL_WINDOW),
            closed: false,
            out: Vec::new(),
        };
        client.out.extend_from_slice(H2_PREFACE);
        frame::write_frame(
            frame::SETTINGS,
            0,
            0,
            &settings::recv_window_payload(),
            &mut client.out,
        );
        if let Some(growth) = settings::conn_window_growth() {
            frame::write_frame(frame::WINDOW_UPDATE, 0, 0, &growth, &mut client.out);
        }
        client
    }

    /// Open a new stream. Sends immediately once the peer's SETTINGS arrive.
    pub fn submit(&mut self, request: H2Request, streaming: bool) -> io::Result<u32> {
        if self.closed {
            return Err(closed());
        }
        if self.active.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-http h2: a stream is already active on this connection",
            ));
        }
        let id = self.next_stream;
        self.next_stream = id
            .checked_add(2)
            .ok_or_else(|| proto("client stream ids exhausted"))?;
        self.active = Some(StreamState::new(
            id,
            request,
            streaming,
            self.peer.initial_window,
        ));
        if self.ready {
            self.send_request()?;
        }
        Ok(id)
    }

    /// Take the driver's result, once the request has completed or failed.
    pub fn take_result(&mut self) -> Option<io::Result<H2Response>> {
        self.active.as_mut().and_then(|stream| stream.result.take())
    }

    /// The response head, once received (streaming mode).
    pub fn take_head(&mut self) -> Option<H2Head> {
        self.active.as_mut().and_then(|stream| stream.head.take())
    }

    /// Drain the DATA frames received so far (streaming mode).
    pub fn take_chunks(&mut self) -> Vec<Vec<u8>> {
        self.active
            .as_mut()
            .map(|stream| stream.chunks.drain(..).collect())
            .unwrap_or_default()
    }

    /// The bytes the connection wants written to the transport.
    pub fn take_out(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }

    /// Whether the active response body has ended.
    pub fn body_done(&self) -> bool {
        self.active.as_ref().is_some_and(|stream| stream.body_done)
    }

    /// Whether no exchange is in flight, so the connection may be pooled.
    pub fn is_idle(&self) -> bool {
        self.active.is_none()
    }

    /// Whether the connection saw GOAWAY or a fatal error and must not be reused.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Clear the finished stream, leaving the connection ready for the next one.
    pub fn release_stream(&mut self) {
        if self.body_done() {
            self.active = None;
        }
    }

    /// Fail the active stream because the transport died.
    pub fn fail_transport(&mut self, e: io::Error) {
        self.closed = true;
        self.fail_active(e);
    }

    /// Feed decrypted plaintext; frames are dispatched as they complete.
    pub fn feed(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if self.inbuf.is_empty() {
            let used = self.parse(bytes)?;
            if used < bytes.len() {
                self.inbuf = bytes[used..].to_vec();
            }
            return Ok(());
        }
        let mut buf = std::mem::take(&mut self.inbuf);
        buf.extend_from_slice(bytes);
        if buf.len() > MAX_INBUF {
            return Err(proto("stitched frame too large"));
        }
        let used = self.parse(&buf)?;
        self.inbuf = buf[used..].to_vec();
        Ok(())
    }

    fn parse(&mut self, data: &[u8]) -> io::Result<usize> {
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
            self.dispatch(head, payload)?;
            pos += total;
            if self.closed {
                break;
            }
        }
        Ok(pos)
    }

    fn dispatch(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        match head.kind {
            frame::DATA => self.recv_data(head, payload),
            frame::HEADERS => self.recv_headers(head, payload),
            frame::CONTINUATION => self.recv_continuation(head, payload),
            frame::SETTINGS => self.recv_settings(head, payload),
            frame::PING => self.recv_ping(head, payload),
            frame::WINDOW_UPDATE => self.recv_window(head, payload),
            frame::RST_STREAM => self.recv_reset(head),
            frame::GOAWAY => {
                self.closed = true;
                self.fail_active(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "rt-http h2: connection closed by peer",
                ));
                Ok(())
            }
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
        if let Some(stream) = self.active.as_mut() {
            stream.send_window.shift(delta);
        }
        self.ready = true;
        self.write_settings_ack();
        let unsent = self.active.as_ref().is_some_and(|stream| !stream.sent);
        if unsent {
            self.send_request()?;
        }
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
        } else if self.active.as_ref().is_some_and(|s| s.id == head.stream_id) {
            if let Some(stream) = self.active.as_mut() {
                stream.send_window.add(inc)?;
            }
        }
        self.flush_pending();
        Ok(())
    }

    fn recv_reset(&mut self, head: frame::Header) -> io::Result<()> {
        if self.active.as_ref().is_some_and(|s| s.id == head.stream_id) {
            self.fail_active(proto("stream reset by peer"));
        }
        Ok(())
    }

    fn recv_headers(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        if !self.active.as_ref().is_some_and(|s| s.id == head.stream_id) {
            return Ok(());
        }
        let fragment = header_fragment(head.flags, payload)?;
        let end_stream = head.flags & frame::END_STREAM != 0;
        if head.flags & frame::END_HEADERS != 0 {
            return self.finish_headers(fragment, end_stream);
        }
        self.header_block.clear();
        self.header_block.extend_from_slice(fragment);
        self.continuation = Some(head.stream_id);
        self.continuation_end = end_stream;
        Ok(())
    }

    fn recv_continuation(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        let Some(id) = self.continuation else {
            return Err(proto("CONTINUATION without HEADERS"));
        };
        if head.stream_id != id {
            return Err(proto("CONTINUATION stream mismatch"));
        }
        self.header_block.extend_from_slice(payload);
        if head.flags & frame::END_HEADERS == 0 {
            return Ok(());
        }
        self.continuation = None;
        let block = std::mem::take(&mut self.header_block);
        self.finish_headers(&block, self.continuation_end)
    }

    fn finish_headers(&mut self, block: &[u8], end_stream: bool) -> io::Result<()> {
        let mut fields = Vec::new();
        self.decoder.decode(block, &mut fields)?;
        let (status, headers) = split_response(fields);
        if status < 200 {
            return Ok(());
        }
        let Some(stream) = self.active.as_mut() else {
            return Ok(());
        };
        stream.status = status;
        stream.reason = status::reason(status);
        stream.headers = headers;
        if stream.streaming {
            stream.head = Some(H2Head {
                status: stream.status,
                reason: stream.reason.clone(),
                headers: stream.headers.clone(),
            });
        }
        if end_stream {
            self.complete();
        }
        Ok(())
    }

    fn recv_data(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        if !self.active.as_ref().is_some_and(|s| s.id == head.stream_id) {
            return Ok(());
        }
        let (data, _pad) = data_payload(head.flags, payload)?;
        let end = head.flags & frame::END_STREAM != 0;
        self.ack_data(data.len());
        let Some(stream) = self.active.as_mut() else {
            return Ok(());
        };
        if stream.body_done {
            return Ok(());
        }
        if stream.streaming {
            stream.chunks.push_back(data.to_vec());
        } else {
            stream.body.extend_from_slice(data);
        }
        if end {
            self.complete();
        }
        Ok(())
    }

    fn complete(&mut self) {
        let Some(stream) = self.active.as_mut() else {
            return;
        };
        stream.body_done = true;
        if stream.streaming {
            return;
        }
        stream.result = Some(Ok(H2Response {
            status: stream.status,
            reason: std::mem::take(&mut stream.reason),
            headers: std::mem::take(&mut stream.headers),
            body: std::mem::take(&mut stream.body),
        }));
    }

    fn fail_active(&mut self, e: io::Error) {
        let Some(stream) = self.active.as_mut() else {
            return;
        };
        if stream.body_done {
            return;
        }
        stream.body_done = true;
        stream.result = Some(Err(e));
    }
}

fn closed() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotConnected,
        "rt-http h2: connection is closed",
    )
}
