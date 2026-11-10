//! TURN ops (`op_turn_*`) — Track S, `rt-stun`.
//!
//! An allocation is a live UDP relay plus its long-term credential state. The
//! client ops take the allocation out of the registry for the duration of an
//! await and put it back, the same one-at-a-time discipline the UDP ops use.
//! The minimal server runs every allocation's relay on `rt-net` sockets.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use deno_core::op2;
use deno_core::OpState;
use rt_net::CancelToken;
use rt_ring::{BufRef, Op, Reactor};
use rt_stun::server::Credential;
use rt_stun::turn::{allocate, TurnAllocation, TurnConfig, TurnServer, TurnServerConfig};

use super::super::arena::register_stream_chunk;
use super::super::wire::BodyBytes;
use super::super::BufRefArg;
use super::stun::{bind_addr, resolve_server, Address, UserArg};

#[derive(Default)]
pub(crate) struct TurnState {
    next: u32,
    allocations: HashMap<u32, TurnAllocation>,
    servers: HashMap<u32, TurnServer>,
    cancels: HashMap<u32, Arc<CancelToken>>,
    closed: HashSet<u32>,
}

impl TurnState {
    fn alloc_id(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnAllocateArgs {
    server: String,
    username: String,
    password: String,
    #[serde(rename = "timeoutMs", default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    fingerprint: Option<bool>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnIdArgs {
    id: u32,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnRefreshArgs {
    id: u32,
    #[serde(default)]
    lifetime: Option<u32>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnPeerArgs {
    id: u32,
    peer: Address,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnSendArgs {
    id: u32,
    peer: Address,
    data: BodyBytes,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnServeArgs {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    realm: String,
    #[serde(default)]
    users: Vec<UserArg>,
    #[serde(default, rename = "relayIp")]
    relay_ip: Option<String>,
    #[serde(default, rename = "lifetimeSecs")]
    lifetime_secs: Option<u32>,
    #[serde(default)]
    software: Option<String>,
    #[serde(default)]
    fingerprint: Option<bool>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnAllocateReply {
    id: u32,
    relayed: Address,
    mapped: Address,
    lifetime: u32,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnLifetimeReply {
    lifetime: u32,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnChannelReply {
    channel: u16,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnRecvReply {
    from: Address,
    data: Option<BufRefArg>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnServeReply {
    id: u32,
    port: u16,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TurnOk {
    ok: bool,
}

#[op2]
#[serde]
pub(crate) async fn op_turn_allocate(
    state: Rc<RefCell<OpState>>,
    #[serde] args: TurnAllocateArgs,
) -> Result<TurnAllocateReply, io::Error> {
    let reactor = Arc::clone(
        &state
            .borrow()
            .borrow::<super::super::RuntimeState>()
            .reactor,
    );
    let server = resolve_server(&args.server).await?;
    let config = TurnConfig {
        server,
        username: args.username,
        password: args.password,
        software: Some("jsrex".to_string()),
        fingerprint: args.fingerprint.unwrap_or(true),
        timeout: Duration::from_millis(args.timeout_ms.unwrap_or(40_000)),
    };
    let allocation = allocate(reactor, config)
        .await
        .map_err(|e| io::Error::other(e.to_string()))?;
    let reply = TurnAllocateReply {
        id: 0,
        relayed: allocation.relayed.into(),
        mapped: allocation.mapped.into(),
        lifetime: allocation.lifetime.as_secs() as u32,
    };
    let token = allocation.cancel_token();
    let id = {
        let mut state = state.borrow_mut();
        with_turn(&mut state, |turn| {
            let id = turn.alloc_id();
            turn.allocations.insert(id, allocation);
            turn.cancels.insert(id, token);
            id
        })
    };
    Ok(TurnAllocateReply { id, ..reply })
}

#[op2]
#[serde]
pub(crate) async fn op_turn_refresh(
    state: Rc<RefCell<OpState>>,
    #[serde] args: TurnRefreshArgs,
) -> Result<TurnLifetimeReply, io::Error> {
    let mut allocation = take_allocation(&state, args.id)?;
    let result = allocation
        .refresh(Duration::from_secs(args.lifetime.unwrap_or(600) as u64))
        .await;
    let lifetime = allocation.lifetime.as_secs() as u32;
    put_allocation(&state, args.id, allocation);
    result.map_err(|e| io::Error::other(e.to_string()))?;
    Ok(TurnLifetimeReply { lifetime })
}

#[op2]
#[serde]
pub(crate) async fn op_turn_create_permission(
    state: Rc<RefCell<OpState>>,
    #[serde] args: TurnPeerArgs,
) -> Result<TurnOk, io::Error> {
    let mut allocation = take_allocation(&state, args.id)?;
    let result = allocation.create_permission(socket_addr(args.peer)?).await;
    put_allocation(&state, args.id, allocation);
    result.map_err(|e| io::Error::other(e.to_string()))?;
    Ok(TurnOk { ok: true })
}

#[op2]
#[serde]
pub(crate) async fn op_turn_channel_bind(
    state: Rc<RefCell<OpState>>,
    #[serde] args: TurnPeerArgs,
) -> Result<TurnChannelReply, io::Error> {
    let mut allocation = take_allocation(&state, args.id)?;
    let result = allocation.channel_bind(socket_addr(args.peer)?).await;
    put_allocation(&state, args.id, allocation);
    let channel = result.map_err(|e| io::Error::other(e.to_string()))?;
    Ok(TurnChannelReply { channel })
}

#[op2]
#[serde]
pub(crate) async fn op_turn_send(
    state: Rc<RefCell<OpState>>,
    #[serde] args: TurnSendArgs,
) -> Result<TurnOk, io::Error> {
    let mut allocation = take_allocation(&state, args.id)?;
    let result = allocation
        .send_to(socket_addr(args.peer)?, &args.data.0)
        .await;
    put_allocation(&state, args.id, allocation);
    result.map_err(|e| io::Error::other(e.to_string()))?;
    Ok(TurnOk { ok: true })
}

#[op2]
#[serde]
pub(crate) async fn op_turn_recv(
    state: Rc<RefCell<OpState>>,
    #[serde] args: TurnIdArgs,
) -> Result<TurnRecvReply, io::Error> {
    let mut allocation = take_allocation(&state, args.id)?;
    let result = allocation.recv_from().await;
    put_allocation(&state, args.id, allocation);
    let (from, data) = result.map_err(|e| io::Error::other(e.to_string()))?;
    let data = stage(data);
    Ok(TurnRecvReply {
        from: from.into(),
        data,
    })
}

#[op2]
#[serde]
pub(crate) fn op_turn_close(
    state: &mut OpState,
    #[serde] args: TurnIdArgs,
) -> Result<TurnOk, io::Error> {
    let reactor = Arc::clone(&state.borrow::<super::super::RuntimeState>().reactor);
    with_turn(state, |turn| {
        cancel(&reactor, turn.cancels.remove(&args.id));
        if turn.allocations.remove(&args.id).is_none() {
            turn.closed.insert(args.id);
        }
    });
    Ok(TurnOk { ok: true })
}

#[op2]
#[serde]
pub(crate) fn op_turn_serve(
    state: &mut OpState,
    #[serde] args: TurnServeArgs,
) -> Result<TurnServeReply, io::Error> {
    let reactor = Arc::clone(&state.borrow::<super::super::RuntimeState>().reactor);
    let addr = bind_addr(args.host.as_deref(), args.port.unwrap_or(3478))?;
    let relay_ip = match args.relay_ip.as_deref() {
        Some(ip) => ip
            .parse::<IpAddr>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "rt:turn: bad relay IP"))?,
        None => IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let config = TurnServerConfig {
        realm: args.realm,
        users: args
            .users
            .iter()
            .map(|u| Credential {
                username: u.username.clone(),
                password: u.password.clone(),
            })
            .collect(),
        software: args.software.or_else(|| Some("jsrex".to_string())),
        relay_ip,
        lifetime: Duration::from_secs(args.lifetime_secs.unwrap_or(600) as u64),
        fingerprint: args.fingerprint.unwrap_or(true),
    };
    let server =
        TurnServer::bind(reactor, addr, config).map_err(|e| io::Error::other(e.to_string()))?;
    let port = server.local_addr().port();
    let token = server.cancel_token();
    let id = with_turn(state, |turn| {
        let id = turn.alloc_id();
        turn.servers.insert(id, server);
        turn.cancels.insert(id, token);
        id
    });
    Ok(TurnServeReply { id, port })
}

#[op2]
#[serde]
pub(crate) async fn op_turn_serve_run(state: Rc<RefCell<OpState>>, id: u32) {
    let Ok(mut server) = take_server(&state, id) else {
        return;
    };
    let result = server.run().await;
    put_server(&state, id, server);
    let _ = result;
}

#[op2(fast)]
pub(crate) fn op_turn_serve_close(state: &mut OpState, id: u32) {
    let reactor = Arc::clone(&state.borrow::<super::super::RuntimeState>().reactor);
    with_turn(state, |turn| {
        cancel(&reactor, turn.cancels.remove(&id));
        if turn.servers.remove(&id).is_none() {
            turn.closed.insert(id);
        }
    });
}

fn cancel(reactor: &Reactor, token: Option<Arc<CancelToken>>) {
    if let Some(token) = token {
        if let Some(op) = token.cancel() {
            let _ = reactor.submit(Op::Cancel { target: op });
        }
    }
}

fn take_allocation(state: &Rc<RefCell<OpState>>, id: u32) -> io::Result<TurnAllocation> {
    let mut state = state.borrow_mut();
    with_turn(&mut state, |turn| {
        turn.allocations.remove(&id).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("rt:turn: unknown allocation {id}"),
            )
        })
    })
}

fn put_allocation(state: &Rc<RefCell<OpState>>, id: u32, allocation: TurnAllocation) {
    let mut state = state.borrow_mut();
    with_turn(&mut state, |turn| {
        if !turn.closed.remove(&id) {
            turn.allocations.insert(id, allocation);
        }
    });
}

fn take_server(state: &Rc<RefCell<OpState>>, id: u32) -> io::Result<TurnServer> {
    let mut state = state.borrow_mut();
    with_turn(&mut state, |turn| {
        turn.servers.remove(&id).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("rt:turn: unknown server {id}"),
            )
        })
    })
}

fn put_server(state: &Rc<RefCell<OpState>>, id: u32, server: TurnServer) {
    let mut state = state.borrow_mut();
    with_turn(&mut state, |turn| {
        if !turn.closed.remove(&id) {
            turn.servers.insert(id, server);
        }
    });
}

fn with_turn<R>(state: &mut OpState, f: impl FnOnce(&mut TurnState) -> R) -> R {
    if !state.has::<TurnState>() {
        state.put(TurnState::default());
    }
    f(state.borrow_mut::<TurnState>())
}

fn socket_addr(address: Address) -> io::Result<SocketAddr> {
    let ip = address.host.parse::<IpAddr>().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:turn: peer must be an IP literal",
        )
    })?;
    Ok(SocketAddr::new(ip, address.port))
}

fn stage(bytes: Vec<u8>) -> Option<BufRefArg> {
    if bytes.is_empty() {
        return None;
    }
    let len = bytes.len() as u32;
    let arena = register_stream_chunk(bytes);
    Some(BufRefArg::from(BufRef {
        arena,
        offset: 0,
        len,
    }))
}
