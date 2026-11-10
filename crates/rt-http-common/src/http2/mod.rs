//! HTTP/2 (ADR-0001).
//!
//! Both sides are an in-house framing + connection state machine: `rustls`
//! stays for TLS, HPACK is `httlib-hpack`, and DATA frames parse straight out of
//! the plaintext arena. [`H2Server`] stages a zero-copy request body
//! (`Body::Range`); [`H2Client`] drives `fetch`. Neither is a `Future` — each is a
//! synchronous machine polled once per tick by the reactor (the `h2` crate is
//! gone).

mod client;
mod conn;
mod flow;
mod frame;
mod hpack;
mod recv;
mod send;
mod settings;
mod status;
mod stream;

pub use client::{H2Client, H2Head, H2Request, H2Response};
pub use conn::H2Server;
pub use frame::{NO_ERROR, PROTOCOL_ERROR};
pub use stream::{Body, RequestEvent};

/// ALPN protocol id for HTTP/2 (RFC 7540 §3.3).
pub const ALPN_H2: &[u8] = b"h2";
/// ALPN protocol id for HTTP/1.1.
pub const ALPN_HTTP11: &[u8] = b"http/1.1";
/// The HTTP/2 client connection preface (RFC 9113 §3.4). A cleartext connection
/// whose first bytes are this preface speaks prior-knowledge h2c.
pub const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
