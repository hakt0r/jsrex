use super::*;

#[derive(Default)]
struct ConnectRegistry {
    next: u32,
    tokens: HashMap<u32, Arc<CancelToken>>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TcpConnectArgs {
    id: u32,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default, rename = "timeoutMs")]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct TcpConnectNewReply {
    pub(crate) id: u32,
}

/// `op_net_tcp_connect_new` — reserve a cancellable TCP connect context.
#[op2]
#[serde]
pub(crate) fn op_net_tcp_connect_new(
    state: &mut OpState,
) -> Result<TcpConnectNewReply, io::Error> {
    let token = CancelToken::new();
    let id = with_connects(state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        registry.tokens.insert(id, token);
        id
    });
    Ok(TcpConnectNewReply { id })
}

/// `op_net_tcp_connect` — connect a TCP stream socket through `Op::Connect`.
#[op2]
#[serde]
pub(crate) async fn op_net_tcp_connect(
    state: Rc<RefCell<OpState>>,
    #[serde] args: TcpConnectArgs,
) -> Result<UnixIdReply, io::Error> {
    let token = {
        let mut op_state = state.borrow_mut();
        with_connects(&mut op_state, |registry| registry.tokens.get(&args.id).cloned())
    }
    .ok_or_else(|| unknown_connect(args.id))?;
    let reactor = Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor);
    let result = connect_target(reactor, &args, Arc::clone(&token)).await;
    {
        let mut op_state = state.borrow_mut();
        with_connects(&mut op_state, |registry| {
            registry.tokens.remove(&args.id);
        });
    }
    let socket = result?;
    let fd = socket.local_fd().unwrap_or(-1);
    let id = register_socket(&state, socket);
    Ok(UnixIdReply { id, fd })
}

/// `op_net_tcp_connect_cancel` — interrupt a pending TCP connect.
#[op2(fast)]
pub(crate) fn op_net_tcp_connect_cancel(
    state: &mut OpState,
    id: u32,
) -> Result<(), io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    let op = with_connects(state, |registry| {
        registry.tokens.get(&id).and_then(|token| token.cancel())
    });
    if let Some(op) = op {
        let _ = reactor.submit(Op::Cancel { target: op });
    }
    Ok(())
}

async fn connect_target(
    reactor: Arc<rt_ring::Reactor>,
    args: &TcpConnectArgs,
    token: Arc<CancelToken>,
) -> io::Result<UnixSocket> {
    let host = args
        .host
        .as_deref()
        .filter(|value| !value.is_empty())
        .unwrap_or("127.0.0.1");
    let port = args.port.ok_or_else(|| invalid_connect("connect needs a port"))?;
    let deadline = args
        .timeout_ms
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    if token.is_cancelled() {
        return Err(connect_cancelled());
    }
    let addrs = rt_net::dns::resolve(host, port).await?;
    let mut last = invalid_connect("connect resolved no addresses");
    for addr in addrs {
        match UnixSocket::connect_tcp(Arc::clone(&reactor), addr, deadline, Some(Arc::clone(&token)))
            .await
        {
            Ok(socket) => return Ok(socket),
            Err(error) if token.is_cancelled() => return Err(error),
            Err(error) => last = error,
        }
    }
    Err(last)
}

fn with_connects<R>(state: &mut OpState, f: impl FnOnce(&mut ConnectRegistry) -> R) -> R {
    if !state.has::<ConnectRegistry>() {
        state.put(ConnectRegistry::default());
    }
    f(state.borrow_mut::<ConnectRegistry>())
}

fn unknown_connect(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net tcp: unknown connect {id}"),
    )
}

fn invalid_connect(message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("rt:net tcp: {message}"),
    )
}

fn connect_cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "rt:net tcp: connect cancelled")
}
