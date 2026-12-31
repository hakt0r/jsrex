use super::*;
use std::os::unix::io::{FromRawFd, OwnedFd};

use rt_net::{UnixAddress, UnixDatagram, UnixDatagramMessage};

#[derive(Default)]
struct DgramRegistry {
    next: u32,
    sockets: HashMap<u32, UnixDatagram>,
    busy: HashSet<u32>,
    closed: HashSet<u32>,
    cancels: HashMap<u32, Arc<CancelToken>>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixDgramBindArgs {
    #[serde(default)]
    path: Option<String>,
    #[serde(rename = "abstract", default)]
    abstract_addr: Option<String>,
    #[serde(default)]
    mode: Option<u32>,
    #[serde(default, rename = "passCred")]
    pass_cred: Option<bool>,
    #[serde(default)]
    fd: Option<i32>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixDgramSendArgs {
    id: u32,
    #[serde(default)]
    data: Option<BodyBytes>,
    #[serde(default)]
    path: Option<String>,
    #[serde(rename = "abstract", default)]
    abstract_addr: Option<String>,
    #[serde(default, rename = "timeoutMs")]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixDgramRecvArgs {
    id: u32,
    #[serde(default, rename = "timeoutMs")]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixDgramBindReply {
    pub(crate) id: u32,
    pub(crate) fd: i32,
    pub(crate) path: Option<String>,
    #[serde(rename = "abstract")]
    pub(crate) abstract_addr: Option<String>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixDgramAddrReply {
    pub(crate) path: Option<String>,
    #[serde(rename = "abstract")]
    pub(crate) abstract_addr: Option<String>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixDgramRecvReply {
    pub(crate) data: BufRefArg,
    pub(crate) from: Option<UnixDgramAddrReply>,
    pub(crate) cred: Option<UcredReply>,
}

/// `op_net_unix_dgram_bind` — bind a Unix datagram socket.
#[op2]
#[serde]
pub(crate) fn op_net_unix_dgram_bind(
    state: &mut OpState,
    #[serde] args: UnixDgramBindArgs,
) -> Result<UnixDgramBindReply, io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    let pass_cred = args.pass_cred.unwrap_or(false);
    let (socket, address) = match args.fd.filter(|fd| *fd >= 0) {
        Some(raw) => {
            // SAFETY: the caller hands over an inherited datagram descriptor.
            let owned = unsafe { OwnedFd::from_raw_fd(raw) };
            let local = rt_ring::net::unix_local_address(raw).ok();
            let socket = UnixDatagram::from_owned(reactor, owned, pass_cred)?;
            (socket, local)
        }
        None => {
            let address = unix_address_of(args.path, args.abstract_addr)?;
            let socket = UnixDatagram::bind(reactor, &address, args.mode, pass_cred)?;
            (socket, Some(address))
        }
    };
    let fd = socket.local_fd().unwrap_or(-1);
    let token = socket.cancel_token();
    let id = with_dgram(state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        registry.sockets.insert(id, socket);
        registry.cancels.insert(id, token);
        id
    });
    let (path, abstract_addr) = match address {
        Some(address) => split_address(address),
        None => (None, None),
    };
    Ok(UnixDgramBindReply {
        id,
        fd,
        path,
        abstract_addr,
    })
}

/// `op_net_unix_dgram_send` — send a datagram to a path or abstract address.
#[op2]
#[serde]
pub(crate) async fn op_net_unix_dgram_send(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixDgramSendArgs,
) -> Result<UnixSendReply, io::Error> {
    let data = args.data.map(|bytes| bytes.0).unwrap_or_default();
    let to = unix_address_of(args.path, args.abstract_addr)?;
    let deadline = args
        .timeout_ms
        .filter(|ms| *ms != 0)
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    let (mut socket, _cancel) = take_dgram(&state, args.id)?;
    let result = socket.send_to(&data, &to, deadline).await;
    put_dgram(&state, args.id, socket);
    result.map(|n| UnixSendReply { n })
}

/// `op_net_unix_dgram_recv` — await one datagram with source and credentials.
#[op2]
#[serde]
pub(crate) async fn op_net_unix_dgram_recv(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixDgramRecvArgs,
) -> Result<Option<UnixDgramRecvReply>, io::Error> {
    let nonblocking = args.timeout_ms == Some(0);
    let deadline = args
        .timeout_ms
        .filter(|ms| *ms != 0)
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    let (mut socket, cancel) = take_dgram(&state, args.id)?;
    let result = socket.recv_from(deadline, nonblocking).await;
    if cancel.is_cancelled() {
        if let Ok(Some(message)) = result {
            socket.release_message(message);
        }
        finish_cancelled_dgram(&state, args.id);
        return Ok(None);
    }
    put_dgram(&state, args.id, socket);
    let message = match result? {
        Some(message) => message,
        None => return Ok(None),
    };
    Ok(Some(dgram_reply(message)))
}

/// `op_net_unix_dgram_cancel` — interrupt a pending datagram receive.
#[op2(fast)]
pub(crate) fn op_net_unix_dgram_cancel(state: &mut OpState, id: u32) -> Result<(), io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    let op = with_dgram(state, |registry| {
        registry.cancels.get(&id).and_then(|token| token.interrupt())
    });
    if let Some(op) = op {
        let _ = reactor.submit(Op::Cancel { target: op });
    }
    Ok(())
}

/// `op_net_unix_dgram_close` — cancel receives and close a datagram socket.
#[op2]
#[serde]
pub(crate) async fn op_net_unix_dgram_close(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixIdArgs,
) -> Result<UnixOk, io::Error> {
    let reactor = Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor);
    let socket = {
        let mut op_state = state.borrow_mut();
        with_dgram(&mut op_state, |registry| {
            if let Some(token) = registry.cancels.remove(&args.id) {
                if let Some(op) = token.cancel() {
                    let _ = reactor.submit(Op::Cancel { target: op });
                }
            }
            match registry.sockets.remove(&args.id) {
                Some(socket) => Some(socket),
                None => {
                    if registry.busy.contains(&args.id) {
                        registry.closed.insert(args.id);
                    }
                    None
                }
            }
        })
    };
    if let Some(mut socket) = socket {
        socket.close().await;
    }
    Ok(UnixOk { ok: true })
}

fn dgram_reply(message: UnixDatagramMessage) -> UnixDgramRecvReply {
    let (from_path, from_abstract) = match message.from {
        Some(address) => split_address(address),
        None => (None, None),
    };
    let from = if from_path.is_some() || from_abstract.is_some() {
        Some(UnixDgramAddrReply {
            path: from_path,
            abstract_addr: from_abstract,
        })
    } else {
        None
    };
    let cred = message.cred.map(|cred| UcredReply {
        pid: cred.pid,
        uid: cred.uid,
        gid: cred.gid,
    });
    UnixDgramRecvReply {
        data: BufRefArg::from(message.data),
        from,
        cred,
    }
}

fn split_address(address: UnixAddress) -> (Option<String>, Option<String>) {
    match address {
        UnixAddress::Path(path) => (Some(path), None),
        UnixAddress::Abstract(name) => (None, Some(name)),
    }
}

fn unix_address_of(
    path: Option<String>,
    abstract_addr: Option<String>,
) -> io::Result<UnixAddress> {
    let path = path.filter(|value| !value.is_empty());
    let abstract_addr = abstract_addr.filter(|value| !value.is_empty());
    match (path, abstract_addr) {
        (Some(path), None) => Ok(UnixAddress::Path(path)),
        (None, Some(name)) => Ok(UnixAddress::Abstract(name)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:net unix dgram needs exactly one of path or abstract",
        )),
    }
}

fn with_dgram<R>(state: &mut OpState, f: impl FnOnce(&mut DgramRegistry) -> R) -> R {
    if !state.has::<DgramRegistry>() {
        state.put(DgramRegistry::default());
    }
    f(state.borrow_mut::<DgramRegistry>())
}

fn take_dgram(
    state: &Rc<RefCell<OpState>>,
    id: u32,
) -> io::Result<(UnixDatagram, Arc<CancelToken>)> {
    let mut state = state.borrow_mut();
    with_dgram(&mut state, |registry| match registry.sockets.remove(&id) {
        Some(socket) => {
            let token = registry
                .cancels
                .get(&id)
                .cloned()
                .ok_or_else(|| not_found_dgram(id))?;
            registry.busy.insert(id);
            Ok((socket, token))
        }
        None if registry.busy.contains(&id) => Err(busy_dgram(id)),
        None => Err(not_found_dgram(id)),
    })
}

fn put_dgram(state: &Rc<RefCell<OpState>>, id: u32, socket: UnixDatagram) {
    let mut state = state.borrow_mut();
    with_dgram(&mut state, |registry| {
        registry.busy.remove(&id);
        if !registry.closed.remove(&id) {
            registry.sockets.insert(id, socket);
        }
    });
}

fn finish_cancelled_dgram(state: &Rc<RefCell<OpState>>, id: u32) {
    let mut state = state.borrow_mut();
    with_dgram(&mut state, |registry| {
        registry.busy.remove(&id);
        registry.closed.remove(&id);
        registry.cancels.remove(&id);
    });
}

fn not_found_dgram(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net unix dgram: unknown socket {id}"),
    )
}

fn busy_dgram(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt:net unix dgram: socket {id} has an operation in flight"),
    )
}
