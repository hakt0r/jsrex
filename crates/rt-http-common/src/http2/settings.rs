//! HTTP/2 SETTINGS payload codec (RFC 9113 §6.5). Each entry is 6 bytes: a
//! 16-bit identifier and a 32-bit value.

use std::io;

pub const MAX_CONCURRENT_STREAMS: u16 = 0x3;
pub const INITIAL_WINDOW_SIZE: u16 = 0x4;
pub const MAX_FRAME_SIZE: u16 = 0x5;

/// The server's advertised `SETTINGS_MAX_CONCURRENT_STREAMS` (RFC 9113 §6.5.2).
/// Streams past the limit are refused with `REFUSED_STREAM`, never dropped.
pub const SERVER_MAX_CONCURRENT_STREAMS: u32 = 100;

/// The receive window we advertise. At the protocol default (65 535) a peer may
/// only have that much in flight, so a large download is bounded by
/// `window / RTT` — ~2.6 MB/s on a 25 ms path — instead of by the link.
pub const RECV_WINDOW: u32 = 16 * 1024 * 1024;

/// RFC 9113 §6.9.2 initial flow-control window.
pub const DEFAULT_WINDOW: u32 = 65_535;

/// Our `SETTINGS` payload: raise the per-stream receive window to
/// [`RECV_WINDOW`]. The connection window is raised separately by a
/// `WINDOW_UPDATE`, because SETTINGS only speaks for streams.
pub fn recv_window_payload() -> [u8; 6] {
    let mut payload = [0u8; 6];
    payload[..2].copy_from_slice(&INITIAL_WINDOW_SIZE.to_be_bytes());
    payload[2..].copy_from_slice(&RECV_WINDOW.to_be_bytes());
    payload
}

/// The connection-level `WINDOW_UPDATE` increment that reaches [`RECV_WINDOW`].
pub fn conn_window_growth() -> Option<[u8; 4]> {
    RECV_WINDOW
        .checked_sub(DEFAULT_WINDOW)
        .filter(|n| *n > 0)
        .map(u32::to_be_bytes)
}

pub fn max_concurrent_payload() -> [u8; 6] {
    let mut payload = [0u8; 6];
    payload[..2].copy_from_slice(&MAX_CONCURRENT_STREAMS.to_be_bytes());
    payload[2..].copy_from_slice(&SERVER_MAX_CONCURRENT_STREAMS.to_be_bytes());
    payload
}

/// The peer's settings that shape our side: the initial stream send window and
/// the frame size we may emit.
pub struct Settings {
    pub initial_window: i64,
    pub max_frame: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            initial_window: 65_535,
            max_frame: 16_384,
        }
    }
}

pub fn parse(payload: &[u8]) -> io::Result<Vec<(u16, u32)>> {
    if payload.len() % 6 != 0 {
        return Err(bad("SETTINGS length not a multiple of 6"));
    }
    let mut out = Vec::with_capacity(payload.len() / 6);
    for c in payload.chunks_exact(6) {
        let id = (u16::from(c[0]) << 8) | u16::from(c[1]);
        let value = u32::from_be_bytes([c[2], c[3], c[4], c[5]]);
        out.push((id, value));
    }
    Ok(out)
}

/// Apply the peer's settings, returning the delta to add to every open stream's
/// send window when `INITIAL_WINDOW_SIZE` changed (RFC 9113 §6.9.2).
pub fn apply(settings: &mut Settings, entries: &[(u16, u32)]) -> io::Result<i64> {
    let mut delta = 0;
    for &(id, value) in entries {
        match id {
            INITIAL_WINDOW_SIZE => {
                if value > 0x7fff_ffff {
                    return Err(bad("INITIAL_WINDOW_SIZE too large"));
                }
                delta += i64::from(value) - settings.initial_window;
                settings.initial_window = i64::from(value);
            }
            MAX_FRAME_SIZE => {
                if !(16_384..=16_777_215).contains(&value) {
                    return Err(bad("MAX_FRAME_SIZE out of range"));
                }
                settings.max_frame = value;
            }
            _ => {}
        }
    }
    Ok(delta)
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-http h2: {msg}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_advertises_its_full_receive_window() {
        let payload = recv_window_payload();
        let id = u16::from_be_bytes([payload[0], payload[1]]);
        let value = u32::from_be_bytes([payload[2], payload[3], payload[4], payload[5]]);
        assert_eq!(id, INITIAL_WINDOW_SIZE);
        assert_eq!(value, RECV_WINDOW);
        let growth = conn_window_growth().expect("connection window grows");
        assert_eq!(u32::from_be_bytes(growth), RECV_WINDOW - DEFAULT_WINDOW);
    }
}
