use super::*;

pub(crate) fn take_server(state: &Rc<RefCell<OpState>>, id: u32) -> io::Result<TurnServer> {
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


pub(crate) fn put_server(state: &Rc<RefCell<OpState>>, id: u32, server: TurnServer) {
    let mut state = state.borrow_mut();
    with_turn(&mut state, |turn| {
        if !turn.closed.remove(&id) {
            turn.servers.insert(id, server);
        }
    });
}


pub(crate) fn with_turn<R>(state: &mut OpState, f: impl FnOnce(&mut TurnState) -> R) -> R {
    if !state.has::<TurnState>() {
        state.put(TurnState::default());
    }
    f(state.borrow_mut::<TurnState>())
}


pub(crate) fn socket_addr(address: Address) -> io::Result<SocketAddr> {
    let ip = address.host.parse::<IpAddr>().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:turn: peer must be an IP literal",
        )
    })?;
    Ok(SocketAddr::new(ip, address.port))
}


pub(crate) fn stage(bytes: Vec<u8>) -> Option<BufRefArg> {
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
