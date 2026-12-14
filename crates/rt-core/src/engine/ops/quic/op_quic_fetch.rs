use super::*;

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
pub(crate) fn body_view(body: Vec<u8>) -> Option<BufRefArg> {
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


pub(crate) fn unknown_quic_server(server: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:quic: unknown server {server}"),
    )
}


pub(crate) fn resolve_target(host: &str, port: u16) -> io::Result<SocketAddr> {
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
