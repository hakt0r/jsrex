//! UDP ops (`op_net_udp_*`).
//!
//! A socket lives in a registry in `OpState`, keyed by the id `op_net_udp_bind`
//! returns. Each send/recv op drives the reactor itself and resolves when it is
//! done — the same promise-per-op model as `fetch`/WebSocket, never a callback
//! (CONTRACTS §3). `recv` hands the payload back as an arena `BufRef`, which JS
//! aliases and releases (zero-copy, CONTRACTS §7).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deno_core::op2;
use deno_core::OpState;
use rt_net::{handoff, CancelToken, Datagram, UdpParts, UdpSocket};
use rt_ring::{Op, Reactor};

use super::super::wire::BodyBytes;
use super::super::{BufRefArg, RuntimeState};

/// Live UDP sockets, keyed by the id handed to JS. `closed` remembers sockets
/// closed while a `recv` held them, so the socket is dropped (not re-inserted)
/// when that op finishes.
#[derive(Default)]
pub(crate) struct UdpRegistry {
    next: u32,
    sockets: HashMap<u32, UdpSocket>,
    busy: HashSet<u32>,
    closed: HashSet<u32>,
    cancels: HashMap<u32, Arc<CancelToken>>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpBindArgs {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default, rename = "reuseAddr")]
    reuse_addr: Option<bool>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpIdArgs {
    id: u32,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpAdoptArgs {
    channel: String,
    #[serde(default, rename = "timeoutMs")]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpSendArgs {
    id: u32,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    data: Option<BodyBytes>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpBindReply {
    pub(crate) id: u32,
    pub(crate) port: u16,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpBytesReply {
    pub(crate) n: usize,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpOk {
    pub(crate) ok: bool,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpFrom {
    pub(crate) host: String,
    pub(crate) port: u16,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UdpRecvReply {
    pub(crate) data: BufRefArg,
    pub(crate) from: UdpFrom,
}

/// How often an adopting runtime re-checks the channel while waiting.
const ADOPT_POLL: Duration = Duration::from_millis(2);

/// `op_net_udp_bind` — create and bind a UDP socket; returns its id and port.
#[op2]
#[serde]
pub(crate) fn op_net_udp_bind(
    state: &mut OpState,
    #[serde] args: UdpBindArgs,
) -> Result<UdpBindReply, io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    let addr = bind_addr(args.host.as_deref(), args.port.unwrap_or(0))?;
    let socket = UdpSocket::bind(reactor, addr, args.reuse_addr.unwrap_or(false))?;
    let port = socket.local_addr().port();
    let token = socket.cancel_token();
    let id = with_udp(state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        registry.sockets.insert(id, socket);
        registry.cancels.insert(id, token);
        id
    });
    Ok(UdpBindReply { id, port })
}

/// `op_net_udp_connect` — connect a socket to a peer (connected datagrams).
#[op2]
#[serde]
pub(crate) async fn op_net_udp_connect(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UdpSendArgs,
) -> Result<UdpOk, io::Error> {
    let port = args
        .port
        .ok_or_else(|| invalid("udp connect needs a port"))?;
    let host = args.host.unwrap_or_default();
    let (mut socket, _cancel) = take_socket(&state, args.id)?;
    let result = socket.connect_host(&host, port).await;
    put_socket(&state, args.id, socket);
    result.map(|()| UdpOk { ok: true })
}

/// `op_net_udp_send` — send a datagram, to `host:port` or on a connected socket.
#[op2]
#[serde]
pub(crate) async fn op_net_udp_send(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UdpSendArgs,
) -> Result<UdpBytesReply, io::Error> {
    let data = args.data.map(|b| b.0).unwrap_or_default();
    let (mut socket, _cancel) = take_socket(&state, args.id)?;
    let result = match (args.host, args.port) {
        (Some(host), Some(port)) => socket.send_to_host(&data, &host, port).await,
        _ => socket.send(&data).await,
    };
    put_socket(&state, args.id, socket);
    result.map(|n| UdpBytesReply { n })
}

/// `op_net_udp_recv` — await one datagram; zero-copy payload + source address.
#[op2]
#[serde]
pub(crate) async fn op_net_udp_recv(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UdpIdArgs,
) -> Result<Option<UdpRecvReply>, io::Error> {
    let (mut socket, cancel) = take_socket(&state, args.id)?;
    let result = socket.recv_from().await;
    if cancel.is_cancelled() {
        if let Ok(datagram) = result {
            release_datagram(&state, datagram);
        }
        finish_cancelled(&state, args.id);
        return Ok(None);
    }
    put_socket(&state, args.id, socket);
    let datagram = result?;
    Ok(Some(UdpRecvReply {
        data: datagram.buf.into(),
        from: UdpFrom {
            host: datagram.from.ip().to_string(),
            port: datagram.from.port(),
        },
    }))
}

/// `op_net_udp_handoff` — move a bound socket to another runtime over the named
/// channel. The id becomes invalid here; the receiver owns the descriptor.
#[op2(fast)]
pub(crate) fn op_net_udp_handoff(
    state: &mut OpState,
    id: u32,
    #[string] channel: String,
) -> Result<(), io::Error> {
    let socket = detach_socket(state, id)?;
    let parts = socket.into_parts()?;
    handoff::send(&channel, parts)
}

/// `op_net_udp_adopt` — await a socket passed on `channel` and register it on
/// this runtime's reactor. Resolves `null` after an optional timeout.
#[op2]
#[serde]
pub(crate) async fn op_net_udp_adopt(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UdpAdoptArgs,
) -> Result<Option<UdpBindReply>, io::Error> {
    let reactor = Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor);
    let deadline = args
        .timeout_ms
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    loop {
        if let Some(parts) = handoff::recv(&args.channel)? {
            return register_adopted(&state, reactor, parts).map(Some);
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Ok(None);
        }
        reactor.wait(ADOPT_POLL).await?;
    }
}

/// `op_net_udp_close` — drop a socket (closing its descriptor).
#[op2]
#[serde]
pub(crate) fn op_net_udp_close(
    state: &mut OpState,
    #[serde] args: UdpIdArgs,
) -> Result<UdpOk, io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    with_udp(state, |registry| {
        if let Some(token) = registry.cancels.remove(&args.id) {
            if let Some(op) = token.cancel() {
                let _ = reactor.submit(Op::Cancel { target: op });
            }
        }
        match registry.sockets.remove(&args.id) {
            Some(_) => {}
            None if registry.busy.contains(&args.id) => {
                registry.closed.insert(args.id);
            }
            None => {}
        }
    });
    Ok(UdpOk { ok: true })
}

fn bind_addr(host: Option<&str>, port: u16) -> io::Result<SocketAddr> {
    let ip = match host {
        Some(h) if h.eq_ignore_ascii_case("localhost") => IpAddr::V4(Ipv4Addr::LOCALHOST),
        Some(h) if !h.is_empty() => h
            .parse::<IpAddr>()
            .map_err(|_| invalid("udp bind host must be an IP literal"))?,
        _ => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    };
    Ok(SocketAddr::new(ip, port))
}

fn with_udp<R>(state: &mut OpState, f: impl FnOnce(&mut UdpRegistry) -> R) -> R {
    if !state.has::<UdpRegistry>() {
        state.put(UdpRegistry::default());
    }
    f(state.borrow_mut::<UdpRegistry>())
}

fn register_adopted(
    state: &Rc<RefCell<OpState>>,
    reactor: Arc<Reactor>,
    parts: UdpParts,
) -> io::Result<UdpBindReply> {
    let socket = UdpSocket::from_parts(reactor, parts)?;
    let port = socket.local_addr().port();
    let token = socket.cancel_token();
    let id = {
        let mut op_state = state.borrow_mut();
        with_udp(&mut op_state, |registry| {
            let id = registry.next;
            registry.next = registry.next.wrapping_add(1).max(1);
            registry.sockets.insert(id, socket);
            registry.cancels.insert(id, token);
            id
        })
    };
    Ok(UdpBindReply { id, port })
}

fn detach_socket(state: &mut OpState, id: u32) -> io::Result<UdpSocket> {
    with_udp(state, |registry| {
        registry.cancels.remove(&id);
        match registry.sockets.remove(&id) {
            Some(socket) => Ok(socket),
            None if registry.busy.contains(&id) => Err(busy(id)),
            None => Err(not_found(id)),
        }
    })
}

fn take_socket(state: &Rc<RefCell<OpState>>, id: u32) -> io::Result<(UdpSocket, Arc<CancelToken>)> {
    let mut state = state.borrow_mut();
    with_udp(&mut state, |registry| match registry.sockets.remove(&id) {
        Some(socket) => {
            let token = registry
                .cancels
                .get(&id)
                .cloned()
                .ok_or_else(|| not_found(id))?;
            registry.busy.insert(id);
            Ok((socket, token))
        }
        None if registry.busy.contains(&id) => Err(busy(id)),
        None => Err(not_found(id)),
    })
}

fn finish_cancelled(state: &Rc<RefCell<OpState>>, id: u32) {
    let mut state = state.borrow_mut();
    with_udp(&mut state, |registry| {
        registry.busy.remove(&id);
        registry.closed.remove(&id);
    });
}

fn release_datagram(state: &Rc<RefCell<OpState>>, datagram: Datagram) {
    let reactor = Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor);
    reactor.release(datagram.buf);
}

fn put_socket(state: &Rc<RefCell<OpState>>, id: u32, socket: UdpSocket) {
    let mut state = state.borrow_mut();
    with_udp(&mut state, |registry| {
        registry.busy.remove(&id);
        if !registry.closed.contains(&id) {
            registry.sockets.insert(id, socket);
        }
    });
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("rt:net udp: {message}"),
    )
}

fn busy(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt:net udp: socket {id} has an operation in flight"),
    )
}

fn not_found(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net udp: unknown socket {id}"),
    )
}
