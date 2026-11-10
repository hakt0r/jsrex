//! HTTP/3 ops (`op_quic_*`) — Track K, `rt-quic` (ADR-0004).
//!
//! The server is a reactor source ticked by `drain_route`, exactly like the
//! HTTPS server: `op_quic_dispatch` drains the requests read since the last call
//! and `op_quic_respond` submits the JS handler's answers. The client is also a
//! source (never a second reactor drain): `op_quic_fetch` registers it and awaits
//! a oneshot the tick resolves, so the engine's one-drain-per-tick contract holds.
//!
//! QUIC reassembles stream payload as owned `Bytes` (see ADR-0004), so a body is
//! staged **once** into a runtime-owned native buffer and handed to JS as a
//! `Uint8Array` view (`register_stream_chunk`), the same owned-chunk path the
//! TLS/HTTP-2 fetches use (CONTRACTS §7).

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use deno_core::op2;
use deno_core::OpState;
use rt_ring::{BufRef, Completion};
use rt_signals::Signals;

use super::super::arena::{arena_body, register_stream_chunk};
use super::super::wire::BodyBytes;
use super::super::{BufRefArg, RuntimeState};
use super::http_identities::{build_all, HttpIdentitySpec};

/// Error text handed to JS when an in-flight request is reaped.
const FETCH_TIMEOUT: &str = "rt:quic: fetch timed out";

/// Everything the HTTP/3 ops own: bound servers and in-flight client requests.
pub(crate) struct QuicState {
    servers: HashMap<u32, rt_quic::Server>,
    /// The SNI identity set of a server bound with more than one certificate,
    /// kept here so a reload reaches the live resolver without a rebind.
    resolvers: HashMap<u32, Arc<rt_http::CertResolver>>,
    clients: HashMap<u32, QuicClientEntry>,
    next: u32,
}

impl QuicState {
    pub(crate) fn new() -> Self {
        Self {
            servers: HashMap::new(),
            resolvers: HashMap::new(),
            clients: HashMap::new(),
            next: 1,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.servers.is_empty() && self.clients.is_empty()
    }

    /// One tick: run every server, then every in-flight client. A server that
    /// finished its graceful GOAWAY is dropped once its last connection reaps.
    pub(crate) fn tick(&mut self, signals: &mut Signals, completions: &[Completion]) {
        for server in self.servers.values_mut() {
            let _ = server.tick(signals, completions);
        }
        self.servers.retain(|_, server| !server.is_closed());
        let servers = &self.servers;
        self.resolvers.retain(|id, _| servers.contains_key(id));
        self.tick_clients(completions);
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        id
    }

    /// Tick every in-flight client for this drain and resolve the oneshot of any
    /// that finished or overran its deadline (so a silent server cannot leak it).
    fn tick_clients(&mut self, completions: &[Completion]) {
        let mut done: Vec<u32> = Vec::new();
        for (id, entry) in self.clients.iter_mut() {
            let _ = entry.client.tick(completions);
            if let Some(result) = entry.client.take_result() {
                reply(entry.reply.take(), result);
                done.push(*id);
            } else if entry.client.timed_out() {
                reply(entry.reply.take(), Err(FETCH_TIMEOUT.to_string()));
                done.push(*id);
            }
        }
        for id in done {
            self.clients.remove(&id);
        }
    }
}

fn reply(
    tx: Option<tokio::sync::oneshot::Sender<Result<rt_quic::FetchResponse, String>>>,
    result: Result<rt_quic::FetchResponse, String>,
) {
    if let Some(tx) = tx {
        let _ = tx.send(result);
    }
}

/// A client waiting for its response, keyed by the id `op_quic_fetch` handed out.
pub(crate) struct QuicClientEntry {
    client: rt_quic::Client,
    reply: Option<tokio::sync::oneshot::Sender<Result<rt_quic::FetchResponse, String>>>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct QuicServeArgs {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    cert: String,
    key: String,
    #[serde(rename = "maxConcurrentStreams", default)]
    max_concurrent_streams: Option<u32>,
    #[serde(rename = "idleTimeoutMs", default)]
    idle_timeout_ms: Option<u64>,
    /// Per-host identities selected by SNI. With more than one, the listener
    /// presents the certificate that covers the handshake's server name.
    #[serde(default)]
    identities: Vec<HttpIdentitySpec>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct QuicFetchArgs {
    /// The dial target: an IP literal or `localhost` (DNS is a follow-up).
    address: String,
    port: u16,
    /// The request URI (scheme + authority + path), which `h3` turns into the
    /// `:scheme`/`:authority`/`:path` pseudo-headers.
    target: String,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body: Option<BodyBytes>,
    #[serde(rename = "serverName", default)]
    server_name: Option<String>,
    /// A PEM CA bundle to trust instead of the Mozilla roots.
    #[serde(rename = "caPem", default)]
    ca_pem: Option<String>,
    /// Accept any server certificate (loopback/self-signed dev only).
    #[serde(default)]
    insecure: Option<bool>,
    /// Per-request budget; reaped by the tick when it elapses.
    #[serde(rename = "timeoutMs", default)]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct QuicRespond {
    id: u64,
    status: u16,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body: Option<BodyBytes>,
    /// A body that already lives in a runtime arena or registered chunk: sent
    /// straight from that memory instead of being copied into `body`.
    #[serde(rename = "bodyRef", default)]
    body_ref: Option<BufRefArg>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct QuicServeReply {
    pub(crate) id: u32,
    pub(crate) port: u16,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct QuicRequest {
    pub(crate) id: u64,
    pub(crate) method: String,
    pub(crate) url: String,
    pub(crate) headers: Vec<(String, String)>,
    #[serde(rename = "bodyRef")]
    pub(crate) body_ref: Option<BufRefArg>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct QuicDispatchReply {
    pub(crate) connections: u32,
    pub(crate) count: u32,
    pub(crate) requests: Vec<QuicRequest>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct QuicFetchReply {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    #[serde(rename = "bodyRef")]
    pub(crate) body_ref: Option<BufRefArg>,
}

/// `op_quic_serve` — bind an HTTP/3 (QUIC) server on the reactor.
#[op2]
#[serde]
pub(crate) fn op_quic_serve(
    state: &mut OpState,
    #[serde] args: QuicServeArgs,
) -> Result<QuicServeReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let host = args.host.as_deref().unwrap_or("127.0.0.1");
    let ip: IpAddr = host.parse().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let bind = SocketAddr::new(ip, args.port.unwrap_or(0));
    let mut config = rt_quic::ServeConfig::on_addr(bind)
        .tls(args.cert.into_bytes(), args.key.into_bytes())
        .max_concurrent_streams(
            args.max_concurrent_streams
                .unwrap_or(rt_quic::DEFAULT_MAX_CONCURRENT_STREAMS),
        );
    if let Some(ms) = args.idle_timeout_ms {
        config = config.idle_timeout(Duration::from_millis(ms));
    }
    let resolver = match bind_resolver(args.identities)? {
        Some(resolver) => {
            config =
                config.tls_resolver(Arc::clone(&resolver) as Arc<dyn rt_quic::ResolvesServerCert>);
            Some(resolver)
        }
        None => None,
    };
    let server = rt_quic::serve(Arc::clone(&rt.reactor), config, &mut rt.signals)?;
    let port = server.local_addr().port();
    let id = rt.quic.alloc_id();
    rt.quic.servers.insert(id, server);
    if let Some(resolver) = resolver {
        rt.quic.resolvers.insert(id, resolver);
    }
    Ok(QuicServeReply { id, port })
}

/// `op_quic_set_identities` — replace the SNI identities of a bound server.
/// The listener and live connections are untouched; the next handshake sees the
/// new set. On a bad PEM the old set keeps serving and the error is returned.
#[op2]
pub(crate) fn op_quic_set_identities(
    state: &mut OpState,
    server: u32,
    #[serde] identities: Vec<HttpIdentitySpec>,
) -> Result<(), io::Error> {
    let ids = build_all(identities)?;
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.quic.resolvers.get(&server) {
        Some(resolver) => resolver.reload(&ids, None),
        None => Err(unknown_quic_server(server)),
    }
}

/// A resolver over per-host identities, or `None` for a single fixed identity.
fn bind_resolver(
    identities: Vec<HttpIdentitySpec>,
) -> io::Result<Option<Arc<rt_http::CertResolver>>> {
    if identities.is_empty() {
        return Ok(None);
    }
    let ids = build_all(identities)?;
    Ok(Some(Arc::new(rt_http::CertResolver::new(&ids, None)?)))
}

/// `op_quic_dispatch` — the requests drained for `server` since the last call.
#[op2]
#[serde]
pub(crate) fn op_quic_dispatch(
    state: &mut OpState,
    server: u32,
) -> Result<QuicDispatchReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.quic.servers.get_mut(&server) else {
        return Err(unknown_quic_server(server));
    };
    let requests: Vec<QuicRequest> = server
        .dispatch()
        .into_iter()
        .map(|r| QuicRequest {
            id: r.id,
            method: r.method,
            url: r.target,
            headers: r.headers,
            body_ref: body_view(r.body),
        })
        .collect();
    Ok(QuicDispatchReply {
        connections: server.connection_count(),
        count: requests.len() as u32,
        requests,
    })
}

/// `op_quic_respond` — submit the JS handler's responses for `server`.
#[op2]
pub(crate) fn op_quic_respond(
    state: &mut OpState,
    server: u32,
    #[serde] descriptors: Vec<QuicRespond>,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    if !rt.quic.servers.contains_key(&server) {
        return Err(unknown_quic_server(server));
    }
    let mapped = descriptors
        .into_iter()
        .map(|d| response_descriptor(rt, d))
        .collect::<io::Result<Vec<_>>>()?;
    match rt.quic.servers.get_mut(&server) {
        Some(server) => server.respond(mapped),
        None => return Err(unknown_quic_server(server)),
    }
    Ok(())
}

fn response_descriptor(
    rt: &mut RuntimeState,
    d: QuicRespond,
) -> io::Result<rt_quic::ResponseDescriptor> {
    let body = match d.body_ref {
        Some(r) => arena_body(rt, r.into())?,
        None => d.body.map(|b| Bytes::from(b.0)).unwrap_or_default(),
    };
    Ok(rt_quic::ResponseDescriptor {
        id: d.id,
        status: d.status,
        headers: d.headers,
        body,
    })
}

/// `op_quic_connections` — the live connection count for a bound server.
#[op2(fast)]
pub(crate) fn op_quic_connections(state: &mut OpState, server: u32) -> u32 {
    state
        .borrow::<RuntimeState>()
        .quic
        .servers
        .get(&server)
        .map(|s| s.connection_count())
        .unwrap_or(0)
}

/// `op_quic_close` — start a graceful close (GOAWAY) for a bound server. The
/// server stays in the state until every connection has reaped.
#[op2(fast)]
pub(crate) fn op_quic_close(state: &mut OpState, server: u32) -> bool {
    match state
        .borrow_mut::<RuntimeState>()
        .quic
        .servers
        .get_mut(&server)
    {
        Some(bound) => {
            bound.shutdown();
            true
        }
        None => false,
    }
}

/// `op_quic_fetch` — make one HTTP/3 request; resolves when its response is read.
/// The client is ticked by `drain_route`; this awaits the oneshot that tick sends.
#[op2]
#[serde]
pub(crate) async fn op_quic_fetch(
    state: Rc<std::cell::RefCell<OpState>>,
    #[serde] args: QuicFetchArgs,
) -> Result<QuicFetchReply, io::Error> {
    let reactor = {
        let state = state.borrow();
        Arc::clone(&state.borrow::<RuntimeState>().reactor)
    };
    let remote = resolve_target(&args.address, args.port)?;
    let request = rt_quic::FetchRequest {
        method: args.method.unwrap_or_else(|| "GET".to_string()),
        target: args.target,
        headers: args.headers,
        body: args.body.map(|b| b.0).unwrap_or_default(),
    };
    let server_name = args.server_name.unwrap_or_else(|| "localhost".to_string());
    let options = rt_quic::ClientOptions {
        ca_pem: args.ca_pem.map(String::into_bytes),
        insecure: args.insecure.unwrap_or(false),
        timeout: args
            .timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(rt_quic::DEFAULT_TIMEOUT),
    };
    let client = rt_quic::Client::connect(reactor, remote, &server_name, request, options)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut state = state.borrow_mut();
        let rt = &mut *state.borrow_mut::<RuntimeState>();
        let id = rt.alloc_handle();
        rt.quic.clients.insert(
            id,
            QuicClientEntry {
                client,
                reply: Some(tx),
            },
        );
    }
    let result = rx
        .await
        .map_err(|_| io::Error::other("rt:quic: client dropped before completing"))?;
    let response = result.map_err(io::Error::other)?;
    Ok(QuicFetchReply {
        status: response.status,
        headers: response.headers,
        body_ref: body_view(response.body),
    })
}

/// Stage a body **once** into a runtime-owned native buffer and return the
/// `BufRef` JS aliases as a `Uint8Array` view (CONTRACTS §7). `None` for empty.
fn body_view(body: Vec<u8>) -> Option<BufRefArg> {
    if body.is_empty() {
        return None;
    }
    let len = body.len() as u32;
    let arena = register_stream_chunk(body);
    Some(BufRefArg::from(BufRef {
        arena,
        offset: 0,
        len,
    }))
}

fn unknown_quic_server(server: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:quic: unknown server {server}"),
    )
}

fn resolve_target(host: &str, port: u16) -> io::Result<SocketAddr> {
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
    }
    let ip: IpAddr = host.parse().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:quic: address must be an IP literal",
        )
    })?;
    Ok(SocketAddr::new(ip, port))
}
