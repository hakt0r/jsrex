//! RFC 7692 `permessage-deflate`: negotiation and the per-message DEFLATE.
//!
//! Both directions always run without context takeover: every message is a fresh
//! raw-DEFLATE stream ended with `Z_SYNC_FLUSH`, so no sliding window outlives a
//! message. That makes the wire form self-contained and keeps no compressor state
//! on a connection.

use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

use super::frame::WsError;

/// The extension token.
pub const EXTENSION: &str = "permessage-deflate";

/// What the client offers: both directions reset their window per message.
pub const CLIENT_OFFER: &str =
    "permessage-deflate; client_no_context_takeover; server_no_context_takeover";

const TAIL: [u8; 4] = [0x00, 0x00, 0xff, 0xff];
const MIN_WINDOW_BITS: u8 = 8;
const MAX_WINDOW_BITS: u8 = 15;

/// A successfully negotiated `permessage-deflate`, in either direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PerMessageDeflate {
    client_max_window_bits: Option<u8>,
}

impl PerMessageDeflate {
    /// The `Sec-WebSocket-Extensions` value that accepts the offer.
    pub fn response_header(&self) -> String {
        let mut header =
            format!("{EXTENSION}; server_no_context_takeover; client_no_context_takeover");
        if let Some(bits) = self.client_max_window_bits {
            header.push_str(&format!("; client_max_window_bits={bits}"));
        }
        header
    }
}

/// Choose a configuration from a client's `Sec-WebSocket-Extensions` value.
///
/// Returns `None` when the client did not offer `permessage-deflate` or offered
/// parameters this implementation cannot honour; the handshake then simply omits
/// the extension. Malformed parameters decline the offer rather than failing the
/// upgrade.
pub fn server_select(header: Option<&str>) -> Option<PerMessageDeflate> {
    let header = header?;
    header.split(',').find_map(select_offer_part)
}

/// Validate the server's `Sec-WebSocket-Extensions` value against our offer.
pub fn client_validate(header: Option<&str>) -> Result<Option<PerMessageDeflate>, WsError> {
    let Some(header) = header else {
        return Ok(None);
    };
    let mut selected = None;
    for part in header
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        if selected.is_some() {
            return Err(WsError::Protocol(
                "server accepted more than one extension".into(),
            ));
        }
        let offer =
            parse_offer(part).ok_or_else(|| invalid("server sent an unsupported extension"))?;
        if offer.client_max_window_bits.is_some() {
            return Err(invalid(
                "server chose client_max_window_bits without an offer",
            ));
        }
        if !offer.server_no_context_takeover {
            return Err(invalid("server did not accept server_no_context_takeover"));
        }
        selected = Some(PerMessageDeflate {
            client_max_window_bits: None,
        });
    }
    Ok(selected)
}

/// Compress one message payload, without the sync-flush tail.
pub fn compress(payload: &[u8]) -> Result<Vec<u8>, WsError> {
    let mut deflate = Compress::new(Compression::default(), false);
    let mut out = vec![0u8; payload.len().saturating_add(64)];
    let mut read = 0usize;
    let mut written = 0usize;
    loop {
        if written == out.len() {
            out.resize(out.len().saturating_mul(2).max(64), 0);
        }
        let before_in = deflate.total_in();
        let before_out = deflate.total_out();
        let status = deflate
            .compress(&payload[read..], &mut out[written..], FlushCompress::Sync)
            .map_err(|e| invalid(&format!("deflate failed: {e}")))?;
        let gained_in = (deflate.total_in() - before_in) as usize;
        let gained_out = (deflate.total_out() - before_out) as usize;
        read += gained_in;
        written += gained_out;
        let full = written == out.len();
        if read == payload.len() && !full {
            break;
        }
        if matches!(status, Status::StreamEnd) {
            break;
        }
        if gained_in == 0 && gained_out == 0 && !full {
            return Err(invalid("deflate made no progress"));
        }
    }
    out.truncate(written);
    if !out.ends_with(&TAIL) {
        return Err(invalid("deflate output lacks the sync-flush tail"));
    }
    out.truncate(out.len() - TAIL.len());
    Ok(out)
}

/// Decompress one message payload, refusing an output larger than `max`.
pub fn decompress(payload: &[u8], max: usize) -> Result<Vec<u8>, WsError> {
    let mut input = Vec::with_capacity(payload.len() + TAIL.len());
    input.extend_from_slice(payload);
    input.extend_from_slice(&TAIL);
    let limit = max.saturating_add(1).max(1);
    let initial = payload.len().saturating_mul(4).max(64).min(limit);
    let mut out = vec![0u8; initial];
    let mut inflate = Decompress::new(false);
    let mut read = 0usize;
    let mut written = 0usize;
    loop {
        if written == out.len() {
            if written > max {
                return Err(WsError::TooLarge(written));
            }
            out.resize(out.len().saturating_add(out.len().max(64)), 0);
        }
        let before_in = inflate.total_in();
        let before_out = inflate.total_out();
        let status = inflate
            .decompress(&input[read..], &mut out[written..], FlushDecompress::Sync)
            .map_err(|e| invalid(&format!("inflate failed: {e}")))?;
        let gained_in = (inflate.total_in() - before_in) as usize;
        let gained_out = (inflate.total_out() - before_out) as usize;
        read += gained_in;
        written += gained_out;
        let full = written == out.len();
        if matches!(status, Status::StreamEnd) {
            break;
        }
        if read == input.len() && !full {
            break;
        }
        if gained_in == 0 && gained_out == 0 && !full {
            return Err(invalid("inflate made no progress"));
        }
    }
    if written > max {
        return Err(WsError::TooLarge(written));
    }
    out.truncate(written);
    Ok(out)
}

struct Offer {
    client_max_window_bits: Option<Option<u8>>,
    server_max_window_bits: Option<u8>,
    server_no_context_takeover: bool,
}

fn select_offer_part(part: &str) -> Option<PerMessageDeflate> {
    let offer = parse_offer(part.trim())?;
    if offer
        .server_max_window_bits
        .is_some_and(|bits| bits < MAX_WINDOW_BITS)
    {
        return None;
    }
    Some(PerMessageDeflate {
        client_max_window_bits: offer
            .client_max_window_bits
            .map(|value| value.unwrap_or(MAX_WINDOW_BITS)),
    })
}

fn parse_offer(part: &str) -> Option<Offer> {
    let mut pieces = part.split(';');
    if !pieces.next()?.trim().eq_ignore_ascii_case(EXTENSION) {
        return None;
    }
    let mut offer = Offer {
        client_max_window_bits: None,
        server_max_window_bits: None,
        server_no_context_takeover: false,
    };
    let mut client_no_context_takeover = false;
    for piece in pieces.map(str::trim) {
        if piece.is_empty() {
            return None;
        }
        let (name, value) = split_parameter(piece)?;
        match name.to_ascii_lowercase().as_str() {
            "client_max_window_bits" => {
                if offer.client_max_window_bits.is_some() {
                    return None;
                }
                offer.client_max_window_bits = Some(match value {
                    Some(text) => Some(window_bits(text)?),
                    None => None,
                });
            }
            "server_max_window_bits" => {
                if offer.server_max_window_bits.is_some() {
                    return None;
                }
                offer.server_max_window_bits = Some(window_bits(value?)?);
            }
            "server_no_context_takeover" => {
                if value.is_some() || offer.server_no_context_takeover {
                    return None;
                }
                offer.server_no_context_takeover = true;
            }
            "client_no_context_takeover" => {
                if value.is_some() || client_no_context_takeover {
                    return None;
                }
                client_no_context_takeover = true;
            }
            _ => return None,
        }
    }
    Some(offer)
}

fn split_parameter(piece: &str) -> Option<(&str, Option<&str>)> {
    match piece.split_once('=') {
        Some((name, value)) => {
            let name = name.trim();
            let value = value.trim();
            if name.is_empty() {
                return None;
            }
            let value = value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(value);
            (!value.is_empty()).then_some((name, Some(value)))
        }
        None if piece.is_empty() => None,
        None => Some((piece.trim(), None)),
    }
}

fn window_bits(value: &str) -> Option<u8> {
    let bits = value.parse::<u8>().ok()?;
    (MIN_WINDOW_BITS..=MAX_WINDOW_BITS)
        .contains(&bits)
        .then_some(bits)
}

fn invalid(message: &str) -> WsError {
    WsError::Protocol(format!("permessage-deflate: {message}"))
}
