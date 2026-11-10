use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use super::super::wire::{BodyBytes, Bytes};
use super::super::BufRefArg;

#[path = "net_body.rs"]
mod net_body;
#[path = "net_drain.rs"]
mod net_drain;
#[path = "net_forward.rs"]
mod net_forward;
#[path = "net_serve.rs"]
mod net_serve;
#[path = "net_sse.rs"]
mod net_sse;

pub(crate) use self::net_body::{
    op_net_body_register, op_net_file_info, op_net_request_cancel, op_net_request_pull,
};
pub(crate) use self::net_drain::{
    op_net_drain, op_net_respond, op_net_stream_cancel, op_net_stream_credit, op_net_stream_open,
    op_net_stream_write, op_net_submit,
};
pub(crate) use self::net_forward::{
    op_net_request_forward, op_net_request_forward_cancel, op_net_request_forward_id,
    op_net_request_respond, op_net_request_take, op_net_request_wait,
};
pub(crate) use self::net_serve::{
    op_net_adopted, op_net_adopted_wait, op_net_close, op_net_connections, op_net_handoff,
    op_net_serve, AdoptedWait,
};
pub(crate) use self::net_sse::{op_net_sse, op_net_sse_new};

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ServeArgs {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    unix: Option<String>,
    #[serde(default)]
    backlog: Option<i32>,
    /// Bind with `SO_REUSEPORT` so several runtimes/threads can share `addr:port`
    /// and let the kernel load-balance accepts (the scaling listener pool).
    #[serde(default, rename = "reusePort")]
    reuse_port: Option<bool>,
    /// Worker-side: serve connections handed in over the named
    /// [`rt_ring::net::handoff`] channel instead of binding a listener
    /// (`serve({ adopt: "name" })`).
    #[serde(default)]
    adopt: Option<String>,
    /// Acceptor-side: bind a listener but never read a request — hand every
    /// accepted connection to the named channel (`serve({ passTo: "name" })`).
    #[serde(default, rename = "passTo")]
    pass_to: Option<String>,
    /// Fan accepts across this many native `SO_REUSEPORT` acceptor threads on
    /// the `passTo` channel (see `rt:net`'s `serve({ threads: N })`). The threads
    /// only accept; the serving runtime(s) adopt from `passTo`. `1` keeps the
    /// single-threaded path.
    #[serde(default)]
    threads: Option<usize>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ServeReply {
    pub(crate) id: u32,
    pub(crate) port: u16,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct RequestBodyReply {
    pub(crate) chunks: Vec<Bytes>,
    pub(crate) done: bool,
    pub(crate) cancelled: bool,
}

/// One tick's drained requests for the plaintext server, as a single packed
/// blob (see [`NetServer::drain_fast`]). `sse` tells the glue to take the SSE
/// fallback path for this tick.
#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct FastReply {
    connections: u32,
    blob: Bytes,
    pub(crate) sse: bool,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct ResponseDescriptor {
    pub(crate) status: u16,
    /// Response headers packed as `name\0value\0…` (one string, not an array of
    /// pairs). See [`RequestReply::headers`].
    #[serde(default)]
    pub(crate) headers: String,
    #[serde(default)]
    pub(crate) body: Option<BodyBytes>,
    /// A zero-copy body: a range of an external arena (a JS
    /// `ArrayBuffer`/`SharedArrayBuffer` registered by `op_net_body_register`).
    #[serde(rename = "bodyRef", default)]
    pub(crate) body_ref: Option<BufRefArg>,
    /// A zero-copy file body: the path is opened + `mmap`'d and sent in place.
    #[serde(rename = "bodyFile", default)]
    pub(crate) body_file: Option<String>,
    /// Whether the handler marked this response an SSE stream (`sse(...)`).
    #[serde(default)]
    pub(crate) sse: bool,
    /// The native cell driving the SSE stream, when `sse` is set.
    #[serde(rename = "sseCell", default)]
    pub(crate) sse_cell: Option<u32>,
    /// The single-use id of a streaming response body (see
    /// [`op_net_stream_open`](super::net_drain::op_net_stream_open)).
    #[serde(default)]
    pub(crate) stream: Option<u32>,
    /// The request body stream to free once this response is submitted.
    #[serde(rename = "requestStream", default)]
    pub(crate) request_stream: Option<u32>,
    /// The connection this response belongs to. Async handlers submit their
    /// response a tick or more after the request drained, when the per-drain
    /// request metadata is gone, so the descriptor carries its own target.
    #[serde(default)]
    pub(crate) conn: Option<u32>,
    /// Whether the originating request allowed the connection to stay alive.
    #[serde(default)]
    pub(crate) keep: Option<bool>,
}

/// The plaintext server's streaming response registry. The head is sent by
/// `respond` (the descriptor carries `transfer-encoding: chunked`); chunks are
/// written per tick by `op_net_stream_write`.
pub(crate) struct NetStream {
    pub(crate) server: u32,
    pub(crate) conn: u64,
}

static NET_STREAMS: OnceLock<Mutex<HashMap<u32, NetStream>>> = OnceLock::new();
static NEXT_NET_STREAM: AtomicU32 = AtomicU32::new(1);

fn streams() -> &'static Mutex<HashMap<u32, NetStream>> {
    NET_STREAMS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn open_stream(server: u32, conn: u64) -> u32 {
    let id = NEXT_NET_STREAM.fetch_add(1, Ordering::Relaxed);
    let id = if id == 0 {
        NEXT_NET_STREAM.fetch_add(1, Ordering::Relaxed)
    } else {
        id
    };
    if let Ok(mut map) = streams().lock() {
        map.insert(id, NetStream { server, conn });
    }
    id
}

pub(crate) fn stream_target(server: u32, id: u32) -> Option<u64> {
    let map = streams().lock().ok()?;
    map.get(&id)
        .filter(|stream| stream.server == server)
        .map(|stream| stream.conn)
}

pub(crate) fn finish_stream(server: u32, id: u32) {
    if let Ok(mut map) = streams().lock() {
        if map.get(&id).is_some_and(|stream| stream.server == server) {
            map.remove(&id);
        }
    }
}

pub(crate) fn forget_server(server: u32) {
    if let Ok(mut map) = streams().lock() {
        map.retain(|_, stream| stream.server != server);
    }
}

pub(crate) fn unknown_server(server: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net: unknown server {server}"),
    )
}
