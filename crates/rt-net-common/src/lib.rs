//! Shared internals for the `rt-net` split: HTTP/1.1 message types, WebSocket
//! framing, arena and socket plumbing, URLs, SSE types, and the descriptor
//! handoff registry.
//!
//! Everything here is engine-free and holds no client or server policy; both
//! `rt-net-client` and `rt-net-server` build on it.

pub mod arena;
pub mod handoff;
pub mod http;
pub mod sse;
pub mod sys;
pub mod url;
pub mod ws;
