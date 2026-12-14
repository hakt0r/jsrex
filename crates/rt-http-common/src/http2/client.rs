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

mod h2client;
