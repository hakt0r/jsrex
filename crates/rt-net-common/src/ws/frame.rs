//! RFC 6455 frame codec.
//!
//! A frame is parsed straight out of the caller's slice and handed back with its
//! payload **unmasked and owned**. Unmasking an inbound client frame is a copy
//! the protocol forces (the XOR cannot be done in the kernel's buffer), so it is
//! explicit and named here — the same copy free path as HTTP does not exist for
//! a masked frame. Control frames are at most 125 bytes, so their copy is tiny.

use std::fmt;

/// The opcode for a continuation frame.
pub const OP_CONTINUATION: u8 = 0x0;
/// The opcode for a text data frame.
pub const OP_TEXT: u8 = 0x1;
/// The opcode for a binary data frame.
pub const OP_BINARY: u8 = 0x2;
/// The opcode for a close control frame.
pub const OP_CLOSE: u8 = 0x8;
/// The opcode for a ping control frame.
pub const OP_PING: u8 = 0x9;
/// The opcode for a pong control frame.
pub const OP_PONG: u8 = 0xA;

/// The largest reassembled message accepted by default (16 MiB).
pub const DEFAULT_MAX_MESSAGE: usize = 16 * 1024 * 1024;

/// A frame-level protocol violation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsError {
    /// The bytes violate RFC 6455 framing.
    Protocol(String),
    /// A text message was not valid UTF-8.
    InvalidUtf8,
    /// A message exceeded the configured size limit.
    TooLarge(usize),
    /// The connection is closing or closed.
    Closed,
}

impl fmt::Display for WsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WsError::Protocol(m) => write!(f, "websocket protocol error: {m}"),
            WsError::InvalidUtf8 => write!(f, "websocket text frame is not valid UTF-8"),
            WsError::TooLarge(n) => write!(f, "websocket message of {n} bytes exceeds the limit"),
            WsError::Closed => write!(f, "websocket is closed"),
        }
    }
}

impl std::error::Error for WsError {}

/// One parsed frame: final bit, RSV1, opcode, and unmasked payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub fin: bool,
    pub rsv1: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// Parse one frame from the front of `buf`, rejecting RSV1.
///
/// Returns `Ok(None)` when `buf` holds only part of a frame (call again with more
/// bytes), or `Ok(Some((frame, used)))` when a whole frame is present. When
/// `expect_mask` is set (the server's view of a client frame) a frame that is not
/// masked is rejected, and vice versa for a client's view of a server frame.
pub fn parse_frame(buf: &[u8], expect_mask: bool) -> Result<Option<(Frame, usize)>, WsError> {
    parse_frame_with(buf, expect_mask, false)
}

/// Parse one frame, allowing RSV1 only when a compression extension is active.
/// RSV1 on a control frame is always a protocol error.
pub fn parse_frame_with(
    buf: &[u8],
    expect_mask: bool,
    allow_rsv1: bool,
) -> Result<Option<(Frame, usize)>, WsError> {
    parse_frame_capped(buf, expect_mask, allow_rsv1, DEFAULT_MAX_MESSAGE)
}

/// Parse one frame, rejecting a data payload above `max_payload` **before** any
/// bytes are accumulated for it.
pub(super) fn parse_frame_capped(
    buf: &[u8],
    expect_mask: bool,
    allow_rsv1: bool,
    max_payload: usize,
) -> Result<Option<(Frame, usize)>, WsError> {
    if buf.len() < 2 {
        return Ok(None);
    }
    let (fin, rsv1, opcode) = decode_b0(buf[0], allow_rsv1)?;
    let masked = buf[1] & 0x80 != 0;
    if masked != expect_mask {
        return Err(WsError::Protocol(format!(
            "frame {} expected",
            if expect_mask {
                "must be masked"
            } else {
                "must not be masked"
            }
        )));
    }
    let control = opcode & 0x08 != 0;
    if control && rsv1 {
        return Err(WsError::Protocol("control frame must not set RSV1".into()));
    }
    let Some((payload_len, after_len)) = decode_length(buf)? else {
        return Ok(None);
    };
    if control {
        if !fin {
            return Err(WsError::Protocol(
                "control frame must not be fragmented".into(),
            ));
        }
        if payload_len > 125 {
            return Err(WsError::Protocol(
                "control frame payload exceeds 125 bytes".into(),
            ));
        }
    } else if payload_len > max_payload {
        return Err(WsError::TooLarge(payload_len));
    }
    let mask_len = if masked { 4 } else { 0 };
    let start = after_len + mask_len;
    if buf.len() < start + payload_len {
        return Ok(None);
    }
    let mut payload = buf[start..start + payload_len].to_vec();
    if masked {
        unmask(
            &mut payload,
            [
                buf[after_len],
                buf[after_len + 1],
                buf[after_len + 2],
                buf[after_len + 3],
            ],
        );
    }
    Ok(Some((
        Frame {
            fin,
            rsv1,
            opcode,
            payload,
        },
        start + payload_len,
    )))
}

/// The byte length of a frame whose payload is `payload_len` bytes.
pub fn frame_len(payload_len: usize, masked: bool) -> usize {
    header_len(payload_len) + if masked { 4 } else { 0 } + payload_len
}

/// Write a frame into `out`, returning the number of bytes written. `out` must
/// be at least [`frame_len(payload.len(), mask.is_some())`](frame_len) bytes.
pub fn write_frame(
    opcode: u8,
    fin: bool,
    payload: &[u8],
    mask: Option<[u8; 4]>,
    out: &mut [u8],
) -> usize {
    write_frame_rsv1(opcode, fin, false, payload, mask, out)
}

/// Write a frame with an explicit RSV1 bit (permessage-deflate).
pub fn write_frame_rsv1(
    opcode: u8,
    fin: bool,
    rsv1: bool,
    payload: &[u8],
    mask: Option<[u8; 4]>,
    out: &mut [u8],
) -> usize {
    let mut w = crate::http::Cursor::new(out);
    let fin_bit = if fin { 0x80 } else { 0 };
    let rsv1_bit = if rsv1 { 0x40 } else { 0 };
    w.put(&[fin_bit | rsv1_bit | (opcode & 0x0f)]);
    let mask_bit = if mask.is_some() { 0x80 } else { 0 };
    encode_length(payload.len(), mask_bit, &mut w);
    match mask {
        Some(key) => {
            w.put(&key);
            for (i, byte) in payload.iter().enumerate() {
                w.put(&[byte ^ key[i & 3]]);
            }
        }
        None => w.put(payload),
    }
    w.len()
}

/// The largest message payload that fits one unmasked frame in a `slot_size`
/// transmit buffer (10 bytes is the widest frame header).
pub const fn max_frame_payload(slot_size: usize) -> usize {
    slot_size.saturating_sub(10)
}

/// Append `payload` to `out` as one RFC 6455 message, split into frames of at
/// most `max_frame` payload bytes: the first carries `opcode`, the rest are
/// continuations, and only the last has FIN set. This is what lets a message
/// larger than one transmit slot be sent over the fixed-size slot.
pub fn append_message(out: &mut Vec<u8>, opcode: u8, payload: &[u8], max_frame: usize) {
    append_message_rsv1(out, opcode, payload, max_frame, false);
}

/// Append a message, setting RSV1 on its first frame only.
pub fn append_message_rsv1(
    out: &mut Vec<u8>,
    opcode: u8,
    payload: &[u8],
    max_frame: usize,
    rsv1: bool,
) {
    let max = max_frame.max(1);
    if payload.is_empty() {
        push_frame(out, opcode, true, rsv1, &[]);
        return;
    }
    let mut first = true;
    let mut rest = payload;
    while !rest.is_empty() {
        let n = rest.len().min(max);
        let (head, tail) = rest.split_at(n);
        let op = if first { opcode } else { OP_CONTINUATION };
        push_frame(out, op, tail.is_empty(), first && rsv1, head);
        first = false;
        rest = tail;
    }
}

/// Encode a frame into a fresh `Vec` (clients and tests).
pub fn encode_frame(opcode: u8, fin: bool, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    encode_frame_rsv1(opcode, fin, payload, mask, false)
}

/// Encode a frame with an explicit RSV1 bit.
pub fn encode_frame_rsv1(
    opcode: u8,
    fin: bool,
    payload: &[u8],
    mask: Option<[u8; 4]>,
    rsv1: bool,
) -> Vec<u8> {
    let mut out = vec![0u8; frame_len(payload.len(), mask.is_some())];
    let n = write_frame_rsv1(opcode, fin, rsv1, payload, mask, &mut out);
    out.truncate(n);
    out
}

fn push_frame(out: &mut Vec<u8>, opcode: u8, fin: bool, rsv1: bool, payload: &[u8]) {
    let start = out.len();
    out.resize(start + frame_len(payload.len(), false), 0);
    write_frame_rsv1(opcode, fin, rsv1, payload, None, &mut out[start..]);
}

/// XOR `payload` in place with the 4-byte `mask`.
pub fn unmask(payload: &mut [u8], mask: [u8; 4]) {
    let key = u32::from_ne_bytes(mask);
    let mut chunks = payload.chunks_exact_mut(4);
    for chunk in &mut chunks {
        let word = u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) ^ key;
        chunk.copy_from_slice(&word.to_ne_bytes());
    }
    for (i, byte) in chunks.into_remainder().iter_mut().enumerate() {
        *byte ^= mask[i];
    }
}

fn decode_b0(b0: u8, allow_rsv1: bool) -> Result<(bool, bool, u8), WsError> {
    let rsv1 = b0 & 0x40 != 0;
    if b0 & 0x30 != 0 || (rsv1 && !allow_rsv1) {
        return Err(WsError::Protocol("reserved bits must be zero".into()));
    }
    let opcode = b0 & 0x0f;
    match opcode {
        OP_CONTINUATION | OP_TEXT | OP_BINARY | OP_CLOSE | OP_PING | OP_PONG => {}
        _ => return Err(WsError::Protocol(format!("unknown opcode {opcode:#x}"))),
    }
    Ok((b0 & 0x80 != 0, rsv1, opcode))
}

fn decode_length(buf: &[u8]) -> Result<Option<(usize, usize)>, WsError> {
    let len7 = (buf[1] & 0x7f) as usize;
    match len7 {
        126 => {
            if buf.len() < 4 {
                return Ok(None);
            }
            Ok(Some((u16::from_be_bytes([buf[2], buf[3]]) as usize, 4)))
        }
        127 => {
            if buf.len() < 10 {
                return Ok(None);
            }
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&buf[2..10]);
            let len = u64::from_be_bytes(bytes);
            if len >> 63 != 0 {
                return Err(WsError::Protocol(
                    "payload length has the high bit set".into(),
                ));
            }
            Ok(Some((len as usize, 10)))
        }
        n => Ok(Some((n, 2))),
    }
}

fn header_len(len: usize) -> usize {
    if len < 126 {
        2
    } else if len <= u16::MAX as usize {
        4
    } else {
        10
    }
}

fn encode_length(len: usize, mask_bit: u8, w: &mut crate::http::Cursor<'_>) {
    if len < 126 {
        w.put(&[mask_bit | len as u8]);
    } else if len <= u16::MAX as usize {
        w.put(&[mask_bit | 126]);
        w.put(&(len as u16).to_be_bytes());
    } else {
        w.put(&[mask_bit | 127]);
        w.put(&(len as u64).to_be_bytes());
    }
}
