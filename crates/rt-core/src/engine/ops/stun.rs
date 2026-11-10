//! STUN ops (`op_stun_*`) — Track S, `rt-stun`.
//!
//! Binding is one promise (`op_stun_bind`): bind a UDP socket, transact with
//! retransmission/timeout, resolve with the mapped address. The server is a
//! registered `rt-net` UDP socket and `op_stun_serve_run` is the long-lived op
//! that answers requests entirely in Rust — no per-event JS wakeup.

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
use rt_stun::server::{Auth, Credential, ServerConfig, UdpBindingServer};
use rt_stun::ClientOptions;

#[derive(Default)]
pub(crate) struct StunState {
    next: u32,
    servers: HashMap<u32, UdpBindingServer>,
    cancels: HashMap<u32, Arc<CancelToken>>,
    closed: HashSet<u32>,
}

impl StunState {
    fn alloc_id(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }
}

#[derive(
    deno_core::serde::Deserialize, deno_core::serde::Serialize, Clone, Debug, PartialEq, Eq,
)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct Address {
    pub(crate) host: String,
    pub(crate) port: u16,
}

impl From<SocketAddr> for Address {
    fn from(addr: SocketAddr) -> Self {
        Self {
            host: addr.ip().to_string(),
            port: addr.port(),
        }
    }
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UserArg {
    pub(crate) username: String,
    pub(crate) password: String,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StunBindArgs {
    server: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(rename = "timeoutMs", default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    fingerprint: Option<bool>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StunServeArgs {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    realm: Option<String>,
    #[serde(default)]
    users: Vec<UserArg>,
    #[serde(default)]
    software: Option<String>,
    #[serde(default)]
    fingerprint: Option<bool>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StunBindReply {
    mapped: Address,
    #[serde(rename = "responseOrigin")]
    response_origin: Option<Address>,
    #[serde(rename = "otherAddress")]
    other_address: Option<Address>,
    software: Option<String>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StunServeReply {
    id: u32,
    port: u16,
}

#[op2]
#[serde]
pub(crate) async fn op_stun_bind(
    state: Rc<RefCell<OpState>>,
    #[serde] args: StunBindArgs,
) -> Result<StunBindReply, io::Error> {
    let reactor = Arc::clone(
        &state
            .borrow()
            .borrow::<super::super::RuntimeState>()
            .reactor,
    );
    let server = resolve_server(&args.server).await?;
    let options = ClientOptions {
        username: args.username,
        password: args.password,
        software: Some("jsrex".to_string()),
        fingerprint: args.fingerprint.unwrap_or(true),
        timeout: Duration::from_millis(args.timeout_ms.unwrap_or(40_000)),
    };
    let binding = rt_stun::bind(reactor, server, options)
        .await
        .map_err(|e| io::Error::other(e.to_string()))?;
    Ok(StunBindReply {
        mapped: binding.mapped.into(),
        response_origin: binding.response_origin.map(Address::from),
        other_address: binding.other_address.map(Address::from),
        software: binding.software,
    })
}

#[op2]
#[serde]
pub(crate) fn op_stun_serve(
    state: &mut OpState,
    #[serde] args: StunServeArgs,
) -> Result<StunServeReply, io::Error> {
    let reactor = Arc::clone(&state.borrow::<super::super::RuntimeState>().reactor);
    let addr = bind_addr(args.host.as_deref(), args.port.unwrap_or(3478))?;
    let config = ServerConfig {
        software: args.software.clone().or_else(|| Some("jsrex".to_string())),
        auth: auth(&args),
        response_origin: None,
        other_address: None,
        fingerprint: args.fingerprint.unwrap_or(true),
    };
    let server = UdpBindingServer::bind(reactor, addr, config)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let port = server.local_addr().port();
    let token = server.cancel_token();
    let id = with_stun(state, |stun| {
        let id = stun.alloc_id();
        stun.servers.insert(id, server);
        stun.cancels.insert(id, token);
        id
    });
    Ok(StunServeReply { id, port })
}

/// Run the server until it is closed. Every datagram is answered inside this
/// op; JS is never woken per request.
#[op2]
#[serde]
pub(crate) async fn op_stun_serve_run(state: Rc<RefCell<OpState>>, id: u32) {
    loop {
        let Ok(mut server) = take_server(&state, id) else {
            return;
        };
        let result = server.next().await;
        put_server(&state, id, server);
        if result.is_err() {
            return;
        }
    }
}

#[op2(fast)]
pub(crate) fn op_stun_serve_close(state: &mut OpState, id: u32) {
    let reactor = Arc::clone(&state.borrow::<super::super::RuntimeState>().reactor);
    with_stun(state, |stun| {
        if let Some(token) = stun.cancels.remove(&id) {
            if let Some(op) = token.cancel() {
                let _ = reactor.submit(rt_ring::Op::Cancel { target: op });
            }
        }
        if stun.servers.remove(&id).is_none() {
            stun.closed.insert(id);
        }
    });
}

fn take_server(state: &Rc<RefCell<OpState>>, id: u32) -> io::Result<UdpBindingServer> {
    let mut state = state.borrow_mut();
    with_stun(&mut state, |stun| {
        stun.servers.remove(&id).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("rt:stun: unknown server {id}"),
            )
        })
    })
}

fn put_server(state: &Rc<RefCell<OpState>>, id: u32, server: UdpBindingServer) {
    let mut state = state.borrow_mut();
    with_stun(&mut state, |stun| {
        if !stun.closed.remove(&id) {
            stun.servers.insert(id, server);
        }
    });
}

fn with_stun<R>(state: &mut OpState, f: impl FnOnce(&mut StunState) -> R) -> R {
    if !state.has::<StunState>() {
        state.put(StunState::default());
    }
    f(state.borrow_mut::<StunState>())
}

fn auth(args: &StunServeArgs) -> Auth {
    let realm = args.realm.clone();
    let users: Vec<Credential> = args
        .users
        .iter()
        .map(|u| Credential {
            username: u.username.clone(),
            password: u.password.clone(),
        })
        .collect();
    match (realm, args.username.clone(), args.password.clone()) {
        (Some(realm), _, _) if !users.is_empty() => Auth::LongTerm { realm, users },
        (_, Some(username), Some(password)) => {
            Auth::ShortTerm(vec![Credential { username, password }])
        }
        _ => Auth::None,
    }
}

pub(crate) async fn resolve_server(server: &str) -> io::Result<SocketAddr> {
    let (host, port) = split_server(server)?;
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
    }
    let mut addresses = tokio::net::lookup_host((host, port)).await?;
    addresses.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("rt:stun: no address for {host}"),
        )
    })
}

fn split_server(server: &str) -> io::Result<(&str, u16)> {
    if let Some(rest) = server.strip_prefix('[') {
        let (host, tail) = rest.split_once(']').ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:stun: malformed IPv6 address",
            )
        })?;
        let port = tail
            .strip_prefix(':')
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "rt:stun: missing port"))?;
        return Ok((host, parse_port(port)?));
    }
    let (host, port) = server.rsplit_once(':').ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:stun: server must be host:port",
        )
    })?;
    Ok((host, parse_port(port)?))
}

fn parse_port(port: &str) -> io::Result<u16> {
    port.parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "rt:stun: invalid port"))
}

pub(crate) fn bind_addr(host: Option<&str>, port: u16) -> io::Result<SocketAddr> {
    let ip = match host {
        Some(h) if h.eq_ignore_ascii_case("localhost") => IpAddr::V4(Ipv4Addr::LOCALHOST),
        Some(h) if !h.is_empty() => h.parse::<IpAddr>().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:stun: bind host must be an IP literal",
            )
        })?,
        _ => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
    };
    Ok(SocketAddr::new(ip, port))
}
