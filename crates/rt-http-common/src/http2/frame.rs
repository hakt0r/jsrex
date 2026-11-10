//! HTTP/2 frame header codec (RFC 9113 §4.1).
//!
//! A frame header is 9 bytes: a 24-bit length, an 8-bit type, an 8-bit flags
//! field and a 31-bit stream id. The payload is never copied here — callers
//! borrow it out of the receive arena (`parse_header` returns only the header).

pub const HEADER_LEN: usize = 9;

pub const DATA: u8 = 0x0;
pub const HEADERS: u8 = 0x1;
pub const PRIORITY: u8 = 0x2;
pub const RST_STREAM: u8 = 0x3;
pub const SETTINGS: u8 = 0x4;
pub const PUSH_PROMISE: u8 = 0x5;
pub const PING: u8 = 0x6;
pub const GOAWAY: u8 = 0x7;
pub const WINDOW_UPDATE: u8 = 0x8;
pub const CONTINUATION: u8 = 0x9;

pub const END_STREAM: u8 = 0x1;
pub const ACK: u8 = 0x1;
pub const END_HEADERS: u8 = 0x4;
pub const PADDED: u8 = 0x8;
pub const PRIORITY_FLAG: u8 = 0x20;

pub const NO_ERROR: u32 = 0x0;
pub const PROTOCOL_ERROR: u32 = 0x1;
pub const REFUSED_STREAM: u32 = 0x7;
pub const CANCEL: u32 = 0x8;

pub struct Header {
    pub len: u32,
    pub kind: u8,
    pub flags: u8,
    pub stream_id: u32,
}

pub fn parse_header(input: &[u8]) -> Option<Header> {
    if input.len() < HEADER_LEN {
        return None;
    }
    let len = (u32::from(input[0]) << 16) | (u32::from(input[1]) << 8) | u32::from(input[2]);
    let stream_id = ((u32::from(input[5]) & 0x7f) << 24)
        | (u32::from(input[6]) << 16)
        | (u32::from(input[7]) << 8)
        | u32::from(input[8]);
    Some(Header {
        len,
        kind: input[3],
        flags: input[4],
        stream_id,
    })
}

pub fn write_frame(kind: u8, flags: u8, stream_id: u32, payload: &[u8], out: &mut Vec<u8>) {
    out.reserve(HEADER_LEN + payload.len());
    write_header(payload.len() as u32, kind, flags, stream_id, out);
    out.extend_from_slice(payload);
}

pub fn write_goaway(last_stream_id: u32, error_code: u32, out: &mut Vec<u8>) {
    let mut payload = [0u8; 8];
    payload[..4].copy_from_slice(&(last_stream_id & 0x7fff_ffff).to_be_bytes());
    payload[4..].copy_from_slice(&error_code.to_be_bytes());
    write_frame(GOAWAY, 0, 0, &payload, out);
}

pub fn write_rst(stream_id: u32, error_code: u32, out: &mut Vec<u8>) {
    write_frame(RST_STREAM, 0, stream_id, &error_code.to_be_bytes(), out);
}

fn write_header(len: u32, kind: u8, flags: u8, stream_id: u32, out: &mut Vec<u8>) {
    out.push((len >> 16) as u8);
    out.push((len >> 8) as u8);
    out.push(len as u8);
    out.push(kind);
    out.push(flags);
    out.push((stream_id >> 24) as u8);
    out.push((stream_id >> 16) as u8);
    out.push((stream_id >> 8) as u8);
    out.push(stream_id as u8);
}

pub fn end_flag(end_stream: bool) -> u8 {
    if end_stream {
        END_STREAM
    } else {
        0
    }
}

pub fn window_increment(payload: &[u8]) -> Option<u32> {
    if payload.len() != 4 {
        return None;
    }
    Some(
        ((u32::from(payload[0]) & 0x7f) << 24)
            | (u32::from(payload[1]) << 16)
            | (u32::from(payload[2]) << 8)
            | u32::from(payload[3]),
    )
}
