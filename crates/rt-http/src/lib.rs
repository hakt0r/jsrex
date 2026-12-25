//! Track K — HTTP/S over the io_uring reactor.
//!
//! This facade re-exports the three implementation crates so existing paths
//! (`rt_http::Server`, `rt_http::client::…`, `rt_http::tls::…`) keep resolving:
//!
//! * [`rt_http_common`] — shared HTTP/2 framing, TLS and arena plumbing.
//! * [`rt_http_client`] — `fetch("https://…")` and the WebSocket client.
//! * [`rt_http_server`] — the HTTPS/1.1 and h2 server.
//!
//! The engine-free contract is unchanged: this crate has no `deno_core`
//! dependency and `rt-core` registers the frozen [`ops`] names at integration.

/// Frozen op names owned by this crate (see `contracts.md` §2).
///
/// These are the only JS-facing entry points `rt-core` registers under the
/// `op_http_*` prefix. Everything they do funnels through `op_ring_*`.
pub mod ops {
    /// Bind and drive an HTTPS/1.1 server on the reactor.
    pub const OP_SERVE: &str = "op_http_serve";
    /// Perform a client HTTPS request and return the response.
    pub const OP_FETCH: &str = "op_http_fetch";
    /// Register a streamed HTTPS request body before its first chunk arrives.
    pub const OP_FETCH_UPLOAD_REGISTER: &str = "op_http_fetch_upload_register";
    /// Append a chunk to a streamed HTTPS request body, or end it.
    pub const OP_FETCH_UPLOAD: &str = "op_http_fetch_upload";
    /// Abort a streamed HTTPS request body.
    pub const OP_FETCH_UPLOAD_CANCEL: &str = "op_http_fetch_upload_cancel";
    /// The requests drained for a server since the last call.
    pub const OP_DISPATCH: &str = "op_http_dispatch";
    /// Submit the JS handler's responses back to a server.
    pub const OP_RESPOND: &str = "op_http_respond";
    /// Read the current connection count (cheap native cell read).
    pub const OP_CONNECTIONS: &str = "op_http_connections";
    /// Shut a server down.
    pub const OP_CLOSE: &str = "op_http_close";
    /// Allocate the `String` cell that drives an SSE stream.
    pub const OP_SSE_NEW: &str = "op_http_sse_new";
    /// Push an SSE source's current value into its cell.
    pub const OP_SSE: &str = "op_http_sse";
    /// Splice a connection to a local TCP upstream after `101`.
    pub const OP_TUNNEL: &str = "op_http_tunnel";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_SERVE,
        OP_FETCH,
        OP_FETCH_UPLOAD_REGISTER,
        OP_FETCH_UPLOAD,
        OP_FETCH_UPLOAD_CANCEL,
        OP_DISPATCH,
        OP_RESPOND,
        OP_CONNECTIONS,
        OP_CLOSE,
        OP_SSE_NEW,
        OP_SSE,
        OP_TUNNEL,
    ];
}

pub use rt_http_common::{arena, sys, tls};
#[cfg(test)]
pub(crate) use rt_http_common::http2;
pub use rt_http_client as client;
pub use rt_http_server as server;

pub use rt_http_client::{
    cancel_upload, close_idle, fetch, fetch_h2c, fetch_with, fetch_with_config, fetch_with_connect,
    push_upload, register_upload, start_fetch_stream, start_h2c_stream, sweep_idle, ws_connect,
    WsClient, DEFAULT_TIMEOUT,
};
pub use rt_http_server::{
    serve, serve_adopt, BodySource, BodyView, ConnId, DrainedRequests, RequestBody, RequestPull,
    ResponseDescriptor, ServeConfig, Server, StagedRequest, TickReport,
};
pub use rt_http_common::tls::{
    client_config, client_config_from_root_store, client_config_from_root_store_http1,
    client_config_http1, client_config_with_ca_pem, client_config_with_ca_pem_http1, server_config,
    server_config_multi, server_config_resolver, CertIdentity, CertResolver, ClientConfig,
    IdentitySource, ServerConfig,
};

#[cfg(test)]
mod tests;
