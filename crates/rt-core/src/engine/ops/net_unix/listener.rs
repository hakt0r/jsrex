use super::*;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::io::{FromRawFd, OwnedFd};

use rt_net::StreamListener;

#[derive(Default)]
struct StreamRegistry {
    next: u32,
    listeners: HashMap<u32, StreamListener>,
    busy: HashSet<u32>,
    closed: HashSet<u32>,
    cancels: HashMap<u32, Arc<CancelToken>>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StreamListenArgs {
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(rename = "abstract", default)]
    abstract_addr: Option<String>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    backlog: Option<i32>,
    #[serde(default, rename = "reusePort")]
    reuse_port: Option<bool>,
    #[serde(default)]
    fd: Option<i32>,
    #[serde(default)]
    mode: Option<u32>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StreamListenReply {
    pub(crate) id: u32,
    pub(crate) fd: i32,
    pub(crate) port: Option<u16>,
    pub(crate) host: Option<String>,
    pub(crate) path: Option<String>,
    #[serde(rename = "abstract")]
    pub(crate) abstract_addr: Option<String>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StreamAcceptArgs {
    id: u32,
    #[serde(default, rename = "timeoutMs")]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StreamAcceptReply {
    pub(crate) id: u32,
    pub(crate) fd: i32,
}


#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UcredReply {
    pub(crate) pid: i32,
    pub(crate) uid: u32,
    pub(crate) gid: u32,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct StreamPeerAddrReply {
    pub(crate) host: String,
    pub(crate) port: u16,
}

/// `op_net_stream_listen` — bind/listen (Unix path/abstract or TCP) or adopt a
/// listening fd; returns the listener id and its resolved address.
#[op2]
#[serde]
pub(crate) fn op_net_stream_listen(
    state: &mut OpState,
    #[serde] args: StreamListenArgs,
) -> Result<StreamListenReply, io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    let listener = build_listener(reactor, &args)?;
    let fd = listener.raw_fd().unwrap_or(-1);
    let port = listener.local_tcp_addr().map(|addr| addr.port());
    let host = listener.local_tcp_addr().map(|addr| addr.ip().to_string());
    let path = listener.unix_addr().and_then(|address| match address {
        UnixAddress::Path(path) => Some(path.clone()),
        UnixAddress::Abstract(_) => None,
    });
    let abstract_addr = listener.unix_addr().and_then(|address| match address {
        UnixAddress::Abstract(name) => Some(name.clone()),
        UnixAddress::Path(_) => None,
    });
    let token = listener.cancel_token();
    let id = with_stream(state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        registry.listeners.insert(id, listener);
        registry.cancels.insert(id, token);
        id
    });
    Ok(StreamListenReply {
        id,
        fd,
        port,
        host,
        path,
        abstract_addr,
    })
}

fn build_listener(
    reactor: Arc<rt_ring::Reactor>,
    args: &StreamListenArgs,
) -> io::Result<StreamListener> {
    if let Some(raw) = args.fd.filter(|fd| *fd >= 0) {
        // SAFETY: the caller hands over an inherited listener descriptor.
        let owned = unsafe { OwnedFd::from_raw_fd(raw) };
        return StreamListener::from_fd(reactor, owned);
    }
    let transport = args.transport.as_deref().unwrap_or("unix");
    if transport == "tcp" {
        let host = args.host.as_deref().unwrap_or("127.0.0.1");
        let ip: IpAddr = match host {
            "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
            "*" => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            other => other.parse().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "rt:net tcp listen host must be an IP literal",
                )
            })?,
        };
        let addr = SocketAddr::new(ip, args.port.unwrap_or(0));
        StreamListener::bind_tcp(
            reactor,
            addr,
            args.backlog.unwrap_or(1024),
            args.reuse_port.unwrap_or(false),
        )
    } else {
        let path = args.path.clone().filter(|value| !value.is_empty());
        let abstract_addr = args
            .abstract_addr
            .clone()
            .filter(|value| !value.is_empty());
        let address = match (path, abstract_addr) {
            (Some(path), None) => UnixAddress::Path(path),
            (None, Some(name)) => UnixAddress::Abstract(name),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "rt:net unix listen needs exactly one of path or abstract",
                ))
            }
        };
        StreamListener::bind_unix(reactor, &address, args.backlog.unwrap_or(128), args.mode)
    }
}

/// `op_net_stream_accept` — await one connection on a listener.
#[op2]
#[serde]
pub(crate) async fn op_net_stream_accept(
    state: Rc<RefCell<OpState>>,
    #[serde] args: StreamAcceptArgs,
) -> Result<Option<StreamAcceptReply>, io::Error> {
    let (mut listener, cancel) = take_listener(&state, args.id)?;
    let nonblocking = args.timeout_ms == Some(0);
    let deadline = args.timeout_ms.filter(|ms| *ms != 0).map(deadline_in);
    let result = listener.accept(deadline, nonblocking).await;
    if cancel.is_cancelled() {
        if let Ok(Some(mut socket)) = result {
            socket.close().await;
        }
        finish_cancelled_listener(&state, args.id);
        return Ok(None);
    }
    match result {
        Ok(Some(socket)) => {
            let fd = socket.local_fd().unwrap_or(-1);
            put_listener(&state, args.id, listener);
            let id = register_socket(&state, socket);
            Ok(Some(StreamAcceptReply { id, fd }))
        }
        Ok(None) => {
            put_listener(&state, args.id, listener);
            Ok(None)
        }
        Err(error) => {
            put_listener(&state, args.id, listener);
            Err(error)
        }
    }
}

/// `op_net_stream_accept_cancel` — interrupt a pending accept without closing.
#[op2(fast)]
pub(crate) fn op_net_stream_accept_cancel(state: &mut OpState, id: u32) -> Result<(), io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    let op = with_stream(state, |registry| {
        registry.cancels.get(&id).and_then(|token| token.interrupt())
    });
    if let Some(op) = op {
        let _ = reactor.submit(Op::Cancel { target: op });
    }
    Ok(())
}

/// `op_net_stream_close` — close a listener and cancel any pending accept.
#[op2]
#[serde]
pub(crate) async fn op_net_stream_close(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixIdArgs,
) -> Result<UnixOk, io::Error> {
    let reactor = Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor);
    let listener = {
        let mut op_state = state.borrow_mut();
        with_stream(&mut op_state, |registry| {
            if let Some(token) = registry.cancels.remove(&args.id) {
                if let Some(op) = token.cancel() {
                    let _ = reactor.submit(Op::Cancel { target: op });
                }
            }
            match registry.listeners.remove(&args.id) {
                Some(listener) => Some(listener),
                None => {
                    if registry.busy.contains(&args.id) {
                        registry.closed.insert(args.id);
                    }
                    None
                }
            }
        })
    };
    if let Some(mut listener) = listener {
        listener.close().await;
    }
    Ok(UnixOk { ok: true })
}

/// `op_net_stream_peer_cred` — `SO_PEERCRED` for a connected stream.
#[op2]
#[serde]
pub(crate) fn op_net_stream_peer_cred(
    state: &mut OpState,
    #[serde] args: UnixIdArgs,
) -> Result<UcredReply, io::Error> {
    let cred = with_unix(state, |registry| {
        let socket = registry
            .sockets
            .get(&args.id)
            .ok_or_else(|| not_found(args.id))?;
        let fd = socket
            .local_fd()
            .ok_or_else(|| io::Error::other("rt:net stream: socket is closed"))?;
        rt_ring::net::peer_cred(fd)
    })?;
    Ok(UcredReply {
        pid: cred.pid,
        uid: cred.uid,
        gid: cred.gid,
    })
}

/// `op_net_stream_peer_addr` — the peer address of an IP-connected stream.
#[op2]
#[serde]
pub(crate) fn op_net_stream_peer_addr(
    state: &mut OpState,
    #[serde] args: UnixIdArgs,
) -> Result<Option<StreamPeerAddrReply>, io::Error> {
    let addr = with_unix(state, |registry| {
        let socket = registry
            .sockets
            .get(&args.id)
            .ok_or_else(|| not_found(args.id))?;
        socket.peer_addr()
    })?;
    Ok(addr.map(|addr| StreamPeerAddrReply {
        host: addr.ip().to_string(),
        port: addr.port(),
    }))
}

/// `op_net_stream_set_nodelay` — set `TCP_NODELAY` on a connected stream.
#[op2(fast)]
pub(crate) fn op_net_stream_set_nodelay(
    state: &mut OpState,
    id: u32,
    enable: bool,
) -> Result<(), io::Error> {
    with_unix(state, |registry| {
        let socket = registry
            .sockets
            .get(&id)
            .ok_or_else(|| not_found(id))?;
        let fd = socket
            .local_fd()
            .ok_or_else(|| io::Error::other("rt:net stream: socket is closed"))?;
        rt_ring::net::set_nodelay(fd, enable)
    })
}

fn with_stream<R>(state: &mut OpState, f: impl FnOnce(&mut StreamRegistry) -> R) -> R {
    if !state.has::<StreamRegistry>() {
        state.put(StreamRegistry::default());
    }
    f(state.borrow_mut::<StreamRegistry>())
}

fn take_listener(
    state: &Rc<RefCell<OpState>>,
    id: u32,
) -> io::Result<(StreamListener, Arc<CancelToken>)> {
    let mut state = state.borrow_mut();
    with_stream(&mut state, |registry| match registry.listeners.remove(&id) {
        Some(listener) => {
            let token = registry
                .cancels
                .get(&id)
                .cloned()
                .ok_or_else(|| not_found(id))?;
            registry.busy.insert(id);
            Ok((listener, token))
        }
        None if registry.busy.contains(&id) => Err(busy(id)),
        None => Err(not_found(id)),
    })
}

fn put_listener(state: &Rc<RefCell<OpState>>, id: u32, listener: StreamListener) {
    let mut state = state.borrow_mut();
    with_stream(&mut state, |registry| {
        registry.busy.remove(&id);
        if !registry.closed.remove(&id) {
            registry.listeners.insert(id, listener);
        }
    });
}

fn finish_cancelled_listener(state: &Rc<RefCell<OpState>>, id: u32) {
    let mut state = state.borrow_mut();
    with_stream(&mut state, |registry| {
        registry.busy.remove(&id);
        registry.closed.remove(&id);
        registry.cancels.remove(&id);
    });
}

fn deadline_in(ms: u64) -> Instant {
    Instant::now() + Duration::from_millis(ms)
}

pub(crate) fn not_found(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net stream: unknown listener {id}"),
    )
}

pub(crate) fn busy(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt:net stream: listener {id} has an accept in flight"),
    )
}
