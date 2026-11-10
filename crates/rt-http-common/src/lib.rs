//! Shared HTTP/2 framing, TLS and arena plumbing for `rt-http`.
//!
//! Both the client and server crates build on these internals; they are
//! re-exported through the `rt-http` facade so existing paths keep resolving.

pub mod arena;
pub mod http2;
pub mod sys;
pub mod tls;
