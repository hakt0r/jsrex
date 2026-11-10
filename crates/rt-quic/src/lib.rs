//! Track K — HTTP/3 over the io_uring reactor.
//!
//! The turnkey QUIC stack (`quinn` + `h3-quinn`) owns a tokio UDP socket, which
//! would route HTTP/3 through tokio's I/O and bypass the ring — the exact conflict
//! ADR-0001 rejected for HTTP/S. So this crate drives the **runtime-free**
//! `quinn-proto` state machine directly on `rt-ring`'s UDP ops (`RecvMsg`,
//! `SendTo`, `Timeout`) and puts `h3` (framing + QPACK) on top. There is **no
//! `quinn`, no `quinn-udp`, no `hyper`, and no tokio socket** anywhere in the data
//! path; `h3`'s tokio is `sync`-channels only, no I/O backend (ADR-0004).
//!
//! # Zero-copy (ADR-0002, CONTRACTS §7)
//!
//! Inbound datagrams land in an `rt-ring` arena as a `BufRef` and are copied
//! **once** into a `BytesMut` for `quinn-proto`. Outbound ciphertext is copied
//! **once** from `quinn-proto`'s transmit buffer into a transmit arena slot and
//! sent in place. Those ciphertext copies are the one unavoidable cost of a
//! sans-I/O QUIC stack; the *post-decrypt, per-stream* buffers `h3` hands to JS
//! are where the zero-copy `Uint8Array` views live (see ADR-0004).
//!
//! # Engine-free
//!
//! Like every API crate, this one has no `deno_core` dependency. It exposes a
//! plain-Rust API plus the frozen [`ops`] name constants; `rt-core` registers them
//! at integration.

/// Frozen op names owned by this crate (see `contracts.md` §2).
pub mod ops {
    /// Bind and drive an HTTP/3 server on the reactor.
    pub const OP_SERVE: &str = "op_quic_serve";
    /// The requests drained for a server since the last call.
    pub const OP_DISPATCH: &str = "op_quic_dispatch";
    /// Submit the JS handler's responses back to a server.
    pub const OP_RESPOND: &str = "op_quic_respond";
    /// Read the current connection count (cheap native cell read).
    pub const OP_CONNECTIONS: &str = "op_quic_connections";
    /// Shut a server down.
    pub const OP_CLOSE: &str = "op_quic_close";
    /// Perform a client HTTP/3 request and return the response.
    pub const OP_FETCH: &str = "op_quic_fetch";

    /// Every op this crate owns, in freeze order.
    pub const ALL: &[&str] = &[
        OP_SERVE,
        OP_DISPATCH,
        OP_RESPOND,
        OP_CONNECTIONS,
        OP_CLOSE,
        OP_FETCH,
    ];
}

mod arena;
mod config;
mod drive;
mod endpoint;
mod h3_adapter;
mod h3_driver;
mod shutdown;
mod sys;
mod types;
mod waker;

pub mod client;
pub mod server;

pub use client::{fetch, Client, ClientOptions, ClientSession, DEFAULT_TIMEOUT};
pub use rustls::server::ResolvesServerCert;
pub use server::{
    serve, ServeConfig, Server, DEFAULT_IDLE_TIMEOUT, DEFAULT_MAX_CONCURRENT_STREAMS,
};
pub use types::{FetchRequest, FetchResponse, ResponseDescriptor, StagedRequest};
