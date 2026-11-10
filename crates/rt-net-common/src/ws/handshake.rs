//! The RFC 6455 opening handshake: request validation and the `Sec-WebSocket-Accept`.
//!
//! The accept value is `base64(SHA-1(key + GUID))` — SHA-1 is required by the
//! wire format and is *not* a security choice we are free to upgrade. `sha1` and
//! `base64` are the only new dependencies, both exact-pinned.

use base64::Engine;
use sha1::{Digest, Sha1};

use super::frame::WsError;
use super::permessage_deflate::{self, PerMessageDeflate};
use crate::http::{Request, Response};

/// The RFC 6455 magic GUID appended to the client key before hashing.
pub const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// `base64(SHA-1(key + GUID))` for a client's `Sec-WebSocket-Key`.
pub fn accept_key(key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(GUID.as_bytes());
    let digest = hasher.finalize();
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// A fresh 16-byte, base64-encoded `Sec-WebSocket-Key` for a client handshake.
pub fn client_key() -> String {
    let mut bytes = [0u8; 16];
    super::mask::random_bytes(&mut bytes);
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A validated upgrade request: the accept key and any negotiated extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upgrade {
    pub key: String,
    pub deflate: Option<PerMessageDeflate>,
}

/// Validate a request as a WebSocket upgrade and negotiate extensions.
///
/// Checks the `Upgrade`/`Connection` tokens, requires `Sec-WebSocket-Version: 13`,
/// requires a non-empty key, and accepts `permessage-deflate` when the client's
/// offer is usable. An unusable offer simply leaves the extension unset.
pub fn upgrade_request(req: &Request<'_>) -> Result<Upgrade, WsError> {
    let key = upgrade_key(req)?;
    let offer = extension_header(req.headers().get_all("sec-websocket-extensions"));
    let deflate = permessage_deflate::server_select(offer.as_deref());
    Ok(Upgrade { key, deflate })
}

/// Validate a request as a WebSocket upgrade and return its `Sec-WebSocket-Key`.
pub fn upgrade_key(req: &Request<'_>) -> Result<String, WsError> {
    let upgrade = req.headers().get_str("upgrade").unwrap_or("").trim();
    if !upgrade.eq_ignore_ascii_case("websocket") {
        return Err(WsError::Protocol("missing `Upgrade: websocket`".into()));
    }
    if !has_token(req.headers().get_str("connection").unwrap_or(""), "upgrade") {
        return Err(WsError::Protocol("missing `Connection: Upgrade`".into()));
    }
    match req.headers().get_str("sec-websocket-version") {
        Some("13") => {}
        Some(v) => {
            return Err(WsError::Protocol(format!(
                "unsupported Sec-WebSocket-Version {v:?} (need 13)"
            )))
        }
        None => return Err(WsError::Protocol("missing Sec-WebSocket-Version".into())),
    }
    match req.headers().get_str("sec-websocket-key") {
        Some(key) if !key.is_empty() => Ok(key.to_string()),
        _ => Err(WsError::Protocol("missing Sec-WebSocket-Key".into())),
    }
}

/// Fill in the `101 Switching Protocols` headers for `key`'s accept value.
pub fn accept_headers(resp: &mut Response, key: &str) {
    accept_headers_with(resp, key, None);
}

/// Fill in the `101` headers, accepting `deflate` when it was negotiated.
pub fn accept_headers_with(resp: &mut Response, key: &str, deflate: Option<&PerMessageDeflate>) {
    resp.header("upgrade", "websocket");
    resp.header("connection", "Upgrade");
    resp.header("sec-websocket-accept", accept_key(key));
    if let Some(deflate) = deflate {
        resp.header("sec-websocket-extensions", deflate.response_header());
    }
}

pub fn extension_header<'a>(values: impl Iterator<Item = &'a [u8]>) -> Option<String> {
    let parts: Vec<String> = values
        .filter_map(|value| std::str::from_utf8(value).ok().map(str::to_string))
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Whether a comma-separated header value contains `token`, case-insensitively.
fn has_token(value: &str, token: &str) -> bool {
    value
        .split(',')
        .any(|part| part.trim().eq_ignore_ascii_case(token))
}
