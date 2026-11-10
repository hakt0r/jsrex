use std::cell::RefCell;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use super::super::wire::Bytes;

use deno_core::op2;
use deno_core::v8;
use deno_core::OpState;
use tokio::sync::Notify;

pub(crate) use crate::engine::server::http_ws::{
    op_http_ws_close, op_http_ws_connect, op_http_ws_events, op_http_ws_ping, op_http_ws_recv,
    op_http_ws_send, op_http_ws_server_close, op_http_ws_server_ping, op_http_ws_server_send,
    op_http_ws_upgrade,
};

use super::super::RuntimeState;
use super::net::{AdoptedWait, ServeReply};

const ADOPTED_WAIT_MS: u64 = 16;

static HTTP_ADOPT_NOTIFY: Notify = Notify::const_new();

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpTlsIdentity {
    names: Vec<String>,
    #[serde(default)]
    cert: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(rename = "certPath", default)]
    cert_path: Option<String>,
    #[serde(rename = "keyPath", default)]
    key_path: Option<String>,
}

impl HttpTlsIdentity {
    fn build(self) -> io::Result<rt_http::CertIdentity> {
        match (self.cert, self.key, self.cert_path, self.key_path) {
            (Some(cert), Some(key), _, _) => Ok(rt_http::CertIdentity::new(
                self.names,
                cert.into_bytes(),
                key.into_bytes(),
            )),
            (_, _, Some(cert), Some(key)) => {
                rt_http::CertIdentity::from_files(self.names, cert, key)
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:http: a tls identity needs cert+key or certPath+keyPath",
            )),
        }
    }
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpServeArgs {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    /// Default identity (presented when no SNI name matches).
    #[serde(default)]
    cert: Option<String>,
    #[serde(default)]
    key: Option<String>,
    #[serde(rename = "certPath", default)]
    cert_path: Option<String>,
    #[serde(rename = "keyPath", default)]
    key_path: Option<String>,
    /// SNI-selected identities.
    #[serde(default)]
    identities: Vec<HttpTlsIdentity>,
    /// Client-certificate authentication: `required` or `optional`.
    #[serde(rename = "clientAuth", default)]
    client_auth: Option<String>,
    /// CA bundle (PEM) that client certificates must chain to.
    #[serde(rename = "clientCa", default)]
    client_ca: Option<String>,
    /// CA bundle file for client certificates.
    #[serde(rename = "clientCaPath", default)]
    client_ca_path: Option<String>,
    /// Auto-watch file-backed cert/key paths and reload on change.
    #[serde(default)]
    reload: bool,
    #[serde(default)]
    backlog: Option<i32>,
    /// Bind a cleartext listener: prior-knowledge h2c with an HTTP/1.1 fallback.
    #[serde(default)]
    h2c: bool,
    /// Adopt-only: serve TLS/HTTPS state-plane connections from this channel.
    #[serde(rename = "adoptTls", default)]
    adopt_tls: Option<String>,
    /// Bind with `SO_REUSEPORT` so several processes share one listener.
    #[serde(rename = "reusePort", default)]
    reuse_port: bool,
}

/// `op_http_serve` — bind an HTTPS/1.1 listener on the reactor.
///
/// Returns `{ id, port }`. Accepts a single/default identity (`cert` + `key`, or
/// `certPath` + `keyPath`), a list of SNI `identities` (inline or file-backed),
/// `reload` to auto-watch the file-backed paths, and optional client
/// authentication (`clientCa` / `clientCaPath` + `clientAuth`).
#[op2]
#[serde]
pub(crate) fn op_http_serve(
    state: &mut OpState,
    #[serde] mut args: HttpServeArgs,
) -> Result<ServeReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let host = args.host.as_deref().unwrap_or("127.0.0.1");
    let ip: IpAddr = host.parse().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let addr = SocketAddr::new(ip, args.port.unwrap_or(0));

    let mut config = rt_http::ServeConfig::on_addr(addr);
    let identity_free = args.cert.is_none()
        && args.key.is_none()
        && args.cert_path.is_none()
        && args.key_path.is_none()
        && args.identities.is_empty();
    // An adopt-only server never accepts or handshakes; an adopted connection
    // carries its own TLS state, so it needs no certificate of its own.
    if args.adopt_tls.is_some() && identity_free {
        config = config.plaintext();
    } else if args.h2c {
        config = config.plaintext();
    } else {
        let mode = args.client_auth.take();
        let ca = args.client_ca.take();
        let ca_path = args.client_ca_path.take();
        let client_auth = rt_http::tls::ClientAuth::resolve(
            mode.as_deref(),
            ca.map(String::into_bytes),
            ca_path.as_deref(),
        )?;
        match (args.cert, args.key, args.cert_path, args.key_path) {
            (Some(cert), Some(key), _, _) => {
                config = config.tls(cert.into_bytes(), key.into_bytes());
            }
            (_, _, Some(cert), Some(key)) => {
                config = config.tls_default_files(cert, key)?;
            }
            (None, None, None, None) => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "rt:http: default tls needs cert+key or certPath+keyPath",
                ))
            }
        }
        if !args.identities.is_empty() {
            let mut ids = Vec::with_capacity(args.identities.len());
            for i in args.identities {
                ids.push(i.build()?);
            }
            config = config.tls_identities(ids);
        }
        if let Some(auth) = client_auth {
            config = config.client_auth(auth.ca_pem().to_vec(), auth.mode());
        }
    }
    if let Some(backlog) = args.backlog {
        config = config.backlog(backlog);
    }
    config = config.reuse_port(args.reuse_port);

    let server = match args.adopt_tls {
        Some(channel) => {
            rt_http::serve_adopt(Arc::clone(&rt.reactor), config, &mut rt.signals, channel)?
        }
        None => rt_http::serve(Arc::clone(&rt.reactor), config, &mut rt.signals)?,
    };
    let port = server.local_addr().map(|a| a.port()).unwrap_or(0);
    let id = rt.next_http;
    rt.next_http = rt.next_http.wrapping_add(1).max(1);

    // Auto-watch file-backed identities so an edited cert/key file reloads.
    if args.reload {
        let paths = server.identity_file_paths();
        if !paths.is_empty() {
            let mut cells = Vec::new();
            for (cert, key) in paths {
                for path in [cert, key] {
                    let fs =
                        rt_io::FileSignal::new(Arc::clone(&rt.reactor), &mut rt.signals, path)?;
                    cells.push(fs.cell());
                    rt.files.insert(fs.cell(), fs);
                }
            }
            rt.http_file_watches.insert(id, cells);
        }
    }

    rt.http_servers.insert(id, server);
    Ok(ServeReply { id, port })
}

/// `op_http_reload` — re-read a server's file-backed identities and swap them in.
/// The listener and existing connections are unaffected; the next handshake sees
/// the new certificates. Errors (bad PEM) leave the current set serving.
#[op2(fast)]
pub(crate) fn op_http_reload(state: &mut OpState, server: u32) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.http_servers.get_mut(&server) {
        Some(server) => server.reload(),
        None => Err(unknown_http_server(server)),
    }
}

pub(crate) fn unknown_http_server(server: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:http: unknown server {server}"),
    )
}

/// `op_http_dispatch` — pack the requests staged for an HTTPS `server` since
/// the last call into the caller's buffer. Returns the bytes written, or the
/// required capacity negated when `out` is too small. One native call per tick,
/// no per-request serde object graph and no per-tick allocation.
#[op2(fast)]
pub(crate) fn op_http_dispatch(
    state: &mut OpState,
    server: u32,
    #[buffer] out: &mut [u8],
) -> Result<i32, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    match server.dispatch_fast_into(out) {
        Ok(used) => Ok(used as i32),
        Err(required) => Ok(-(required as i32)),
    }
}

/// `op_http_request_pull` — one bounded slice of a streamed request body.
#[op2]
#[serde]
pub(crate) fn op_http_request_pull(
    state: &mut OpState,
    server: u32,
    id: u32,
) -> Result<RequestBodyReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    let pull = server.request_pull(id);
    Ok(RequestBodyReply {
        chunks: pull.chunks.into_iter().map(Bytes).collect(),
        done: pull.done,
        cancelled: pull.cancelled,
    })
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct RequestBodyReply {
    chunks: Vec<Bytes>,
    done: bool,
    cancelled: bool,
}

/// `op_http_request_all_state` — how far a whole-body read has got.
#[op2]
#[serde]
pub(crate) fn op_http_request_all_state(
    state: &mut OpState,
    server: u32,
    id: u32,
) -> Result<RequestBodyAllState, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    let state = server.request_all_state(id);
    Ok(RequestBodyAllState {
        buffered: state.buffered,
        done: state.done,
        cancelled: state.cancelled,
    })
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct RequestBodyAllState {
    buffered: u64,
    done: bool,
    cancelled: bool,
}

/// `op_http_request_take` — the completed body, handed to V8 with no copy.
///
/// A body in the server's body arena comes back as a `Uint8Array` over the
/// cached arena `ArrayBuffer`, plus a `slot` the JS side returns with
/// [`op_http_request_body_release`] once the view is collected. A body that did
/// not fit a slot (or a body too large) stays the owned-bytes path. Returning an
/// arena view is what keeps V8 from collecting a fresh 64 KiB-1 MiB buffer per
/// uploaded request.
#[op2]
pub(crate) fn op_http_request_take<'s>(
    scope: &'s mut v8::PinScope,
    state: &mut OpState,
    server: u32,
    id: u32,
) -> Result<v8::Local<'s, v8::Object>, io::Error> {
    let taken = {
        let rt = &mut *state.borrow_mut::<RuntimeState>();
        let Some(server) = rt.http_servers.get_mut(&server) else {
            return Err(unknown_http_server(server));
        };
        server.request_take(id)
    };
    let out = v8::Object::new(scope);
    match taken {
        Some(rt_http::RequestBody::View(view)) => {
            let built = fill_view(state, scope, out, view);
            if let Err(error) = built {
                release_slot(state, server, view.slot);
                return Err(error);
            }
        }
        Some(rt_http::RequestBody::Bytes(bytes)) => {
            let len = bytes.len();
            let store = v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared();
            let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
            let array = v8::Uint8Array::new(scope, buffer, 0, len)
                .ok_or_else(|| io::Error::other("rt:http: cannot build the request body view"))?;
            set_prop(out, scope, "bytes", array.into())?;
        }
        None => {
            let store = v8::ArrayBuffer::new_backing_store_from_vec(Vec::new()).make_shared();
            let buffer = v8::ArrayBuffer::with_backing_store(scope, &store);
            let array = v8::Uint8Array::new(scope, buffer, 0, 0)
                .ok_or_else(|| io::Error::other("rt:http: cannot build the request body view"))?;
            set_prop(out, scope, "bytes", array.into())?;
        }
    }
    Ok(out)
}

fn fill_view<'s>(
    state: &mut OpState,
    scope: &mut v8::PinScope<'s, '_>,
    out: v8::Local<'s, v8::Object>,
    view: rt_http::BodyView,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let buffer = crate::engine::arena::arena_buffer(rt, scope, view.arena)?;
    let array = v8::Uint8Array::new(scope, buffer, view.offset as usize, view.len as usize)
        .ok_or_else(|| io::Error::other("rt:http: cannot build the request body view"))?;
    set_prop(out, scope, "bytes", array.into())?;
    set_u32(out, scope, "slot", view.slot)
}

fn release_slot(state: &mut OpState, server_id: u32, slot: u32) {
    let state = state.borrow_mut::<RuntimeState>();
    if let Some(server) = state.http_servers.get_mut(&server_id) {
        server.release_body_slot(slot);
    }
}

/// `op_http_request_body_own` — copy a buffered body out of the receive arena
/// into the body arena and describe the view, so the JS read does not create a
/// V8-owned buffer. `bytes` is absent when no slot was available, and the caller
/// falls back to its own copy.
#[op2]
pub(crate) fn op_http_request_body_own<'s>(
    scope: &'s mut v8::PinScope,
    state: &mut OpState,
    server: u32,
    conn: u32,
    arena: u32,
    offset: u32,
    len: u32,
) -> Result<v8::Local<'s, v8::Object>, io::Error> {
    let view = {
        let rt = &mut *state.borrow_mut::<RuntimeState>();
        let Some(server) = rt.http_servers.get_mut(&server) else {
            return Err(unknown_http_server(server));
        };
        server.own_body_ref(conn as u64, rt_ring::BufRef { arena, offset, len })
    };
    let out = v8::Object::new(scope);
    let Some(view) = view else {
        return Ok(out);
    };
    fill_view(state, scope, out, view)?;
    Ok(out)
}

/// `op_http_request_body_release` — return a body-arena slot once JS released
/// the view over it.
#[op2(fast)]
pub(crate) fn op_http_request_body_release(state: &mut OpState, server_id: u32, slot: u32) {
    let state = state.borrow_mut::<RuntimeState>();
    if let Some(server) = state.http_servers.get_mut(&server_id) {
        server.release_body_slot(slot);
    }
}

fn set_prop<'s>(
    obj: v8::Local<'s, v8::Object>,
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
    value: v8::Local<'s, v8::Value>,
) -> Result<(), io::Error> {
    let key = v8::String::new(scope, name)
        .ok_or_else(|| io::Error::other("rt:http: cannot allocate a property name"))?;
    obj.set(scope, key.into(), value);
    Ok(())
}

fn set_u32<'s>(
    obj: v8::Local<'s, v8::Object>,
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
    value: u32,
) -> Result<(), io::Error> {
    let number = v8::Integer::new_from_unsigned(scope, value);
    set_prop(obj, scope, name, number.into())
}

/// `op_http_request_cancel` — cancel a streamed request body and free its state.
#[op2(fast)]
pub(crate) fn op_http_request_cancel(state: &mut OpState, server: u32, id: u32) {
    if let Some(server) = state
        .borrow_mut::<RuntimeState>()
        .http_servers
        .get_mut(&server)
    {
        server.request_cancel(id);
    }
}

/// `op_http_stream_open` — allocate a single-use id for a streaming response.
#[op2(fast)]
pub(crate) fn op_http_stream_open(state: &mut OpState, server: u32) -> Result<u32, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.http_servers.get(&server) {
        Some(s) => Ok(s.stream_open(server)),
        None => Err(unknown_http_server(server)),
    }
}

/// `op_http_stream_credit` — body bytes stream `id` may accept right now.
#[op2(fast)]
pub(crate) fn op_http_stream_credit(state: &mut OpState, server: u32, id: u32) -> u32 {
    state
        .borrow::<RuntimeState>()
        .http_servers
        .get(&server)
        .map(|s| s.stream_credit(server, id) as u32)
        .unwrap_or(0)
}

/// `op_http_stream_write` — queue one chunk of a streaming response body.
/// Returns the accepted prefix length, or `-1` when the stream is gone.
#[op2(fast)]
pub(crate) fn op_http_stream_write(
    state: &mut OpState,
    server: u32,
    id: u32,
    #[buffer] chunk: &[u8],
    done: bool,
) -> i32 {
    match state
        .borrow_mut::<RuntimeState>()
        .http_servers
        .get_mut(&server)
    {
        Some(s) => s.stream_write(server, id, chunk, done),
        None => -1,
    }
}

/// `op_http_stream_cancel` — abort a streaming response body and free its id.
#[op2(fast)]
pub(crate) fn op_http_stream_cancel(state: &mut OpState, server: u32, id: u32) {
    if let Some(s) = state
        .borrow_mut::<RuntimeState>()
        .http_servers
        .get_mut(&server)
    {
        s.stream_cancel(server, id);
    }
}

/// `op_http_tunnel` — splice the pending HTTP/1.1 upgrade on `conn` to a plain
/// TCP `target`, replaying the request head so the upstream answers it. Used
/// for protocols the server does not speak (Tailscale's control protocol).
#[op2(fast)]
pub(crate) fn op_http_tunnel(
    state: &mut OpState,
    server: u32,
    conn: u32,
    #[string] target: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    // A splice that cannot reach the upstream answers 502 itself; from the JS
    // side this request is answered either way, so no error crosses the seam.
    if let Some(server) = rt.http_servers.get_mut(&server) {
        let _ = server.start_tunnel(conn as u64, &target);
    }
    Ok(())
}

/// `op_http_handoff` — move a live TLS/cleartext connection to a same-process
/// runtime over the named state-plane channel. Refuses when bytes are buffered.
#[op2(fast)]
pub(crate) fn op_http_handoff(
    state: &mut OpState,
    server: u32,
    conn: u32,
    #[string] channel: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    let result = server.pass_connection(conn as u64, &channel);
    HTTP_ADOPT_NOTIFY.notify_waiters();
    result
}

/// Wait for WebSocket connections adopted over this server's channel, or for
/// the channel to close. Mirrors `op_net_adopted_wait`.
#[op2]
#[serde]
pub(crate) async fn op_http_adopted_wait(
    state: Rc<RefCell<OpState>>,
    server: u32,
) -> Result<AdoptedWait, io::Error> {
    loop {
        let (ids, closed) = {
            let mut state = state.borrow_mut();
            let rt = &mut *state.borrow_mut::<RuntimeState>();
            let Some(server) = rt.http_servers.get_mut(&server) else {
                return Ok(AdoptedWait {
                    ids: Vec::new(),
                    closed: true,
                });
            };
            let ids: Vec<u32> = server
                .take_adopted_ws()
                .into_iter()
                .map(|id| id as u32)
                .collect();
            (ids, server.adopt_channel_closed())
        };
        if !ids.is_empty() || closed {
            return Ok(AdoptedWait { ids, closed });
        }
        tokio::select! {
            () = HTTP_ADOPT_NOTIFY.notified() => {}
            () = tokio::time::sleep(Duration::from_millis(ADOPTED_WAIT_MS)) => {}
        }
    }
}

/// `op_http_adopted` — WebSocket connections adopted since the last call.
#[op2]
#[serde]
pub(crate) fn op_http_adopted(state: &mut OpState, server: u32) -> Result<Vec<u32>, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    Ok(server
        .take_adopted_ws()
        .into_iter()
        .map(|id| id as u32)
        .collect())
}

/// `op_http_connections` — the live connection count for a bound HTTPS server.
#[op2(fast)]
pub(crate) fn op_http_connections(state: &mut OpState, server: u32) -> u32 {
    state
        .borrow::<RuntimeState>()
        .http_servers
        .get(&server)
        .map(|s| s.connection_count())
        .unwrap_or(0)
}

/// `op_http_close` — drop a bound HTTPS server (its listener closes on drop).
#[op2(fast)]
pub(crate) fn op_http_close(state: &mut OpState, server: u32) -> bool {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let existed = match rt.http_servers.remove(&server) {
        Some(mut s) => {
            s.stream_close_all(server);
            true
        }
        None => false,
    };
    if let Some(cells) = rt.http_file_watches.remove(&server) {
        for cell in cells {
            rt.files.remove(&cell);
            rt.http_watch_seen.remove(&cell);
        }
    }
    HTTP_ADOPT_NOTIFY.notify_waiters();
    existed
}

/// `op_http_sse_new` — allocate the `String` cell that drives an SSE stream.
#[op2(fast)]
pub(crate) fn op_http_sse_new(state: &mut OpState) -> u32 {
    state
        .borrow_mut::<RuntimeState>()
        .signals
        .alloc(String::new())
}

/// `op_http_sse` — push an SSE source's current value into its `String` cell.
#[op2(fast)]
pub(crate) fn op_http_sse(
    state: &mut OpState,
    cell: u32,
    #[string] value: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    if rt.signals.get::<String>(cell).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt:http: cell {cell} is not an SSE source"),
        ));
    }
    rt.signals.set::<String>(cell, value);
    Ok(())
}
