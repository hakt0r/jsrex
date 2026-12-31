//! Track D — networking and the pragmatic Web API subset.
//!
//! This crate is the facade over the split `rt-net-common`, `rt-net-client` and
//! `rt-net-server` crates. It re-exports their union so every existing
//! `rt_net::…` path keeps resolving, and it owns the frozen `ops` name
//! constants.
//!
//! HTTP/1.1 sits on [`rt_ring`]'s TCP ops: a multishot `accept` on the listener
//! and a multishot `recv` per connection. Inbound bytes become `rt_signals`
//! updates applied in **one batch per tick** — nothing here calls into JS, and
//! nothing blocks.
//!
//! # Engine-free
//!
//! No `deno_core` dependency. Every kernel operation still goes through
//! `op_ring_*` underneath.
//!
//! # TLS
//!
//! Not here. [`Url`] carries the scheme so HTTPS can be added as a later stage
//! behind a cleaned-up seam; [`fetch`] rejects non-`http` schemes with a clear
//! message rather than silently downgrading.

/// Frozen op names owned by this crate (see `contracts.md` §2).
///
/// These are the only JS-facing entry points `rt-core` registers under the
/// `op_net_*` prefix. Everything they do funnels through `op_ring_*`.
pub mod ops {
    /// Bind and drive an HTTP/1.1 server on the reactor.
    pub const OP_SERVE: &str = "op_net_serve";
    /// Perform a client request and return the response.
    pub const OP_FETCH: &str = "op_net_fetch";
    /// Register a streamed client request body before its first chunk arrives.
    pub const OP_FETCH_UPLOAD_REGISTER: &str = "op_net_fetch_upload_register";
    /// Append a chunk to a streamed client request body, or end it.
    pub const OP_FETCH_UPLOAD: &str = "op_net_fetch_upload";
    /// Abort a streamed client request body.
    pub const OP_FETCH_UPLOAD_CANCEL: &str = "op_net_fetch_upload_cancel";
    /// Bridge a signal/source to clients as `text/event-stream`.
    pub const OP_SSE: &str = "op_net_sse";
    /// Read the current connection count (cheap native cell read).
    pub const OP_CONNECTIONS: &str = "op_net_connections";
    /// Shut a server (or one connection) down.
    pub const OP_CLOSE: &str = "op_net_close";
    /// Open a client WebSocket: connect + RFC 6455 handshake.
    pub const OP_WS_CONNECT: &str = "op_net_ws_connect";
    /// Read the next WebSocket event (message or control frame).
    pub const OP_WS_RECV: &str = "op_net_ws_recv";
    /// Send a WebSocket message (text or binary).
    pub const OP_WS_SEND: &str = "op_net_ws_send";
    /// Send a WebSocket ping control frame.
    pub const OP_WS_PING: &str = "op_net_ws_ping";
    /// Close a WebSocket with a status code and reason.
    pub const OP_WS_CLOSE: &str = "op_net_ws_close";
    /// Bind a UDP socket.
    pub const OP_UDP_BIND: &str = "op_net_udp_bind";
    /// Connect a UDP socket to a peer (connected datagrams).
    pub const OP_UDP_CONNECT: &str = "op_net_udp_connect";
    /// Send a UDP datagram.
    pub const OP_UDP_SEND: &str = "op_net_udp_send";
    /// Receive a UDP datagram with its source address.
    pub const OP_UDP_RECV: &str = "op_net_udp_recv";
    /// Close a UDP socket.
    pub const OP_UDP_CLOSE: &str = "op_net_udp_close";
    /// Pass a bound UDP socket to another runtime over a named channel.
    pub const OP_UDP_HANDOFF: &str = "op_net_udp_handoff";
    /// Adopt a bound UDP socket passed over a named channel.
    pub const OP_UDP_ADOPT: &str = "op_net_udp_adopt";
    /// Connect a Unix stream socket (path or abstract address).
    pub const OP_UNIX_CONNECT: &str = "op_net_unix_connect";
    /// Send bytes and optional `SCM_RIGHTS` descriptors on a Unix socket.
    pub const OP_UNIX_SEND: &str = "op_net_unix_send";
    /// Receive bytes and any `SCM_RIGHTS` descriptors from a Unix socket.
    pub const OP_UNIX_RECV: &str = "op_net_unix_recv";
    /// Close a Unix socket.
    pub const OP_UNIX_CLOSE: &str = "op_net_unix_close";
    /// Interrupt a pending Unix socket receive without closing the socket.
    pub const OP_UNIX_CANCEL: &str = "op_net_unix_cancel";
    /// Close a raw descriptor received on a Unix socket.
    pub const OP_UNIX_CLOSE_FD: &str = "op_net_unix_close_fd";
    /// Bind or adopt a raw stream listener (Unix or TCP).
    pub const OP_STREAM_LISTEN: &str = "op_net_stream_listen";
    /// Accept one connection from a raw stream listener.
    pub const OP_STREAM_ACCEPT: &str = "op_net_stream_accept";
    /// Cancel a pending accept on a stream listener.
    pub const OP_STREAM_CANCEL: &str = "op_net_stream_accept_cancel";
    /// Close a stream listener.
    pub const OP_STREAM_CLOSE: &str = "op_net_stream_close";
    /// Peer credentials (`SO_PEERCRED`) for a connected stream.
    pub const OP_STREAM_PEER_CRED: &str = "op_net_stream_peer_cred";
    /// Connected peer address for an IP stream.
    pub const OP_STREAM_PEER_ADDR: &str = "op_net_stream_peer_addr";
    /// Set `TCP_NODELAY` on a connected stream.
    pub const OP_STREAM_SET_NODELAY: &str = "op_net_stream_set_nodelay";
    /// Reserve a cancellable outbound TCP connect context.
    pub const OP_TCP_CONNECT_NEW: &str = "op_net_tcp_connect_new";
    /// Connect an outbound TCP stream socket.
    pub const OP_TCP_CONNECT: &str = "op_net_tcp_connect";
    /// Interrupt a pending outbound TCP connect.
    pub const OP_TCP_CONNECT_CANCEL: &str = "op_net_tcp_connect_cancel";
    /// Bind a Unix datagram socket.
    pub const OP_UNIX_DGRAM_BIND: &str = "op_net_unix_dgram_bind";
    /// Send a Unix datagram to a path or abstract address.
    pub const OP_UNIX_DGRAM_SEND: &str = "op_net_unix_dgram_send";
    /// Receive a Unix datagram with source and optional credentials.
    pub const OP_UNIX_DGRAM_RECV: &str = "op_net_unix_dgram_recv";
    /// Cancel a pending datagram receive.
    pub const OP_UNIX_DGRAM_CANCEL: &str = "op_net_unix_dgram_cancel";
    /// Close a Unix datagram socket.
    pub const OP_UNIX_DGRAM_CLOSE: &str = "op_net_unix_dgram_close";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_SERVE,
        OP_FETCH,
        OP_FETCH_UPLOAD_REGISTER,
        OP_FETCH_UPLOAD,
        OP_FETCH_UPLOAD_CANCEL,
        OP_SSE,
        OP_CONNECTIONS,
        OP_CLOSE,
        OP_WS_CONNECT,
        OP_WS_RECV,
        OP_WS_SEND,
        OP_WS_PING,
        OP_WS_CLOSE,
        OP_UDP_BIND,
        OP_UDP_CONNECT,
        OP_UDP_SEND,
        OP_UDP_RECV,
        OP_UDP_CLOSE,
        OP_UDP_HANDOFF,
        OP_UDP_ADOPT,
        OP_UNIX_CONNECT,
        OP_UNIX_SEND,
        OP_UNIX_RECV,
        OP_UNIX_CLOSE,
        OP_UNIX_CANCEL,
        OP_UNIX_CLOSE_FD,
        OP_STREAM_LISTEN,
        OP_STREAM_ACCEPT,
        OP_STREAM_CANCEL,
        OP_STREAM_CLOSE,
        OP_STREAM_PEER_CRED,
        OP_STREAM_PEER_ADDR,
        OP_STREAM_SET_NODELAY,
        OP_TCP_CONNECT_NEW,
        OP_TCP_CONNECT,
        OP_TCP_CONNECT_CANCEL,
        OP_UNIX_DGRAM_BIND,
        OP_UNIX_DGRAM_SEND,
        OP_UNIX_DGRAM_RECV,
        OP_UNIX_DGRAM_CANCEL,
        OP_UNIX_DGRAM_CLOSE,
    ];
}

pub use rt_net_client::{cancel, dns, fetch, stream, udp, unix};
pub use rt_net_common::{handoff, http, sse, sys, url};
pub use rt_net_server::{pool, server};

/// WebSocket core plus the client connection: the split's two halves rejoined.
pub mod ws {
    pub use rt_net_client::ws::{WsClient, WsClientConfig, WsSender};
    pub use rt_net_common::ws::*;
}

#[cfg(test)]
mod tests;

pub use cancel::CancelToken;
pub use dns::resolve as resolve_host;
pub use fetch::{
    cancel_stream, parse_head, pull_stream, register_stream, start_stream, BodyDecoder, BodyKind,
    BodyStream, Chunk, FetchStarted, ParsedHead, Pulled,
};
pub use fetch::{
    cancel_upload, fetch, fetch_with, push_upload, register_upload, FetchRequest, FetchedBody,
    FetchedResponse,
};
pub use handoff::UdpParts;
pub use http::{
    parse_request, parse_response, reason_phrase, Headers, Method, OwnedRequest, ParseError,
    Request, RequestHeaders, Response, ResponseView, Version, MAX_CHUNKED_BODY, MAX_HEADERS,
};
pub use pool::{serve_threads, ServerPool};
pub use server::{
    parse_request_head, serve, serve_on_fd, Bind, ConnId, Connection, H1Body, Handler, ReqStream,
    RequestHead, ServeConfig, Server, TickReport, MAX_REQUEST_BUFFER, PULL_LIMIT,
};
pub use sse::{ServerSentEvent, SseSource};
pub use stream::StreamListener;
pub use udp::{Datagram, UdpSocket};
pub use unix::{UnixAddress, UnixDatagram, UnixDatagramMessage, UnixMessage, UnixSocket, Ucred};
pub use url::{Url, UrlError};
pub use ws::{
    accept_headers, accept_headers_with, accept_key, append_message, append_message_rsv1,
    client_key, close_payload, encode_frame, encode_frame_rsv1, frame_len, max_frame_payload,
    parse_frame, parse_frame_with, permessage_deflate, server_select, upgrade_key, upgrade_request,
    write_frame, write_frame_rsv1, Assembler, Frame, Incoming, PerMessageDeflate, Upgrade,
    WsClient, WsClientConfig, WsError, WsMessage, WsSender, DEFAULT_MAX_MESSAGE, OP_BINARY, OP_CLOSE,
    OP_CONTINUATION, OP_PING, OP_PONG, OP_TEXT,
};
