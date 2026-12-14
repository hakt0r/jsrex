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

mod release_slot;
pub(crate) use release_slot::*;
