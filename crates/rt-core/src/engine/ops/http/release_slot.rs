use super::*;

pub(crate) fn release_slot(state: &mut OpState, server_id: u32, slot: u32) {
    let state = state.borrow_mut::<RuntimeState>();
    if let Some(server) = state.http_servers.get_mut(&server_id) {
        server.release_body_slot(slot);
    }
}


/// `op_http_request_body_own` — copy a buffered body out of the receive arena
/// into the body arena and describe the view, so the JS read does not create a
/// V8-owned buffer. `bytes` is absent when no slot was available, and the caller
/// falls back to its own copy.
#[op2]
pub(crate) fn op_http_request_body_own<'s>(
    scope: &'s mut v8::PinScope,
    state: &mut OpState,
    server: u32,
    conn: u32,
    arena: u32,
    offset: u32,
    len: u32,
) -> Result<v8::Local<'s, v8::Object>, io::Error> {
    let view = {
        let rt = &mut *state.borrow_mut::<RuntimeState>();
        let Some(server) = rt.http_servers.get_mut(&server) else {
            return Err(unknown_http_server(server));
        };
        server.own_body_ref(conn as u64, rt_ring::BufRef { arena, offset, len })
    };
    let out = v8::Object::new(scope);
    let Some(view) = view else {
        return Ok(out);
    };
    fill_view(state, scope, out, view)?;
    Ok(out)
}


/// `op_http_request_body_release` — return a body-arena slot once JS released
/// the view over it.
#[op2(fast)]
pub(crate) fn op_http_request_body_release(state: &mut OpState, server_id: u32, slot: u32) {
    let state = state.borrow_mut::<RuntimeState>();
    if let Some(server) = state.http_servers.get_mut(&server_id) {
        server.release_body_slot(slot);
    }
}


pub(crate) fn set_prop<'s>(
    obj: v8::Local<'s, v8::Object>,
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
    value: v8::Local<'s, v8::Value>,
) -> Result<(), io::Error> {
    let key = v8::String::new(scope, name)
        .ok_or_else(|| io::Error::other("rt:http: cannot allocate a property name"))?;
    obj.set(scope, key.into(), value);
    Ok(())
}


pub(crate) fn set_u32<'s>(
    obj: v8::Local<'s, v8::Object>,
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
    value: u32,
) -> Result<(), io::Error> {
    let number = v8::Integer::new_from_unsigned(scope, value);
    set_prop(obj, scope, name, number.into())
}


/// `op_http_request_cancel` — cancel a streamed request body and free its state.
#[op2(fast)]
pub(crate) fn op_http_request_cancel(state: &mut OpState, server: u32, id: u32) {
    if let Some(server) = state
        .borrow_mut::<RuntimeState>()
        .http_servers
        .get_mut(&server)
    {
        server.request_cancel(id);
    }
}


/// `op_http_stream_open` — allocate a single-use id for a streaming response.
#[op2(fast)]
pub(crate) fn op_http_stream_open(state: &mut OpState, server: u32) -> Result<u32, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.http_servers.get(&server) {
        Some(s) => Ok(s.stream_open(server)),
        None => Err(unknown_http_server(server)),
    }
}


/// `op_http_stream_credit` — body bytes stream `id` may accept right now.
#[op2(fast)]
pub(crate) fn op_http_stream_credit(state: &mut OpState, server: u32, id: u32) -> u32 {
    state
        .borrow::<RuntimeState>()
        .http_servers
        .get(&server)
        .map(|s| s.stream_credit(server, id) as u32)
        .unwrap_or(0)
}


/// `op_http_stream_write` — queue one chunk of a streaming response body.
/// Returns the accepted prefix length, or `-1` when the stream is gone.
#[op2(fast)]
pub(crate) fn op_http_stream_write(
    state: &mut OpState,
    server: u32,
    id: u32,
    #[buffer] chunk: &[u8],
    done: bool,
) -> i32 {
    match state
        .borrow_mut::<RuntimeState>()
        .http_servers
        .get_mut(&server)
    {
        Some(s) => s.stream_write(server, id, chunk, done),
        None => -1,
    }
}


/// `op_http_stream_cancel` — abort a streaming response body and free its id.
#[op2(fast)]
pub(crate) fn op_http_stream_cancel(state: &mut OpState, server: u32, id: u32) {
    if let Some(s) = state
        .borrow_mut::<RuntimeState>()
        .http_servers
        .get_mut(&server)
    {
        s.stream_cancel(server, id);
    }
}


/// `op_http_tunnel` — splice the pending HTTP/1.1 upgrade on `conn` to a plain
/// TCP `target`, replaying the request head so the upstream answers it. Used
/// for protocols the server does not speak (Tailscale's control protocol).
#[op2(fast)]
pub(crate) fn op_http_tunnel(
    state: &mut OpState,
    server: u32,
    conn: u32,
    #[string] target: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    // A splice that cannot reach the upstream answers 502 itself; from the JS
    // side this request is answered either way, so no error crosses the seam.
    if let Some(server) = rt.http_servers.get_mut(&server) {
        let _ = server.start_tunnel(conn as u64, &target);
    }
    Ok(())
}


/// `op_http_handoff` — move a live TLS/cleartext connection to a same-process
/// runtime over the named state-plane channel. Refuses when bytes are buffered.
#[op2(fast)]
pub(crate) fn op_http_handoff(
    state: &mut OpState,
    server: u32,
    conn: u32,
    #[string] channel: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    let result = server.pass_connection(conn as u64, &channel);
    HTTP_ADOPT_NOTIFY.notify_waiters();
    result
}


/// Wait for WebSocket connections adopted over this server's channel, or for
/// the channel to close. Mirrors `op_net_adopted_wait`.
#[op2]
#[serde]
pub(crate) async fn op_http_adopted_wait(
    state: Rc<RefCell<OpState>>,
    server: u32,
) -> Result<AdoptedWait, io::Error> {
    loop {
        let (ids, closed) = {
            let mut state = state.borrow_mut();
            let rt = &mut *state.borrow_mut::<RuntimeState>();
            let Some(server) = rt.http_servers.get_mut(&server) else {
                return Ok(AdoptedWait {
                    ids: Vec::new(),
                    closed: true,
                });
            };
            let ids: Vec<u32> = server
                .take_adopted_ws()
                .into_iter()
                .map(|id| id as u32)
                .collect();
            (ids, server.adopt_channel_closed())
        };
        if !ids.is_empty() || closed {
            return Ok(AdoptedWait { ids, closed });
        }
        tokio::select! {
            () = HTTP_ADOPT_NOTIFY.notified() => {}
            () = tokio::time::sleep(Duration::from_millis(ADOPTED_WAIT_MS)) => {}
        }
    }
}


/// `op_http_adopted` — WebSocket connections adopted since the last call.
#[op2]
#[serde]
pub(crate) fn op_http_adopted(state: &mut OpState, server: u32) -> Result<Vec<u32>, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    Ok(server
        .take_adopted_ws()
        .into_iter()
        .map(|id| id as u32)
        .collect())
}


/// `op_http_connections` — the live connection count for a bound HTTPS server.
#[op2(fast)]
pub(crate) fn op_http_connections(state: &mut OpState, server: u32) -> u32 {
    state
        .borrow::<RuntimeState>()
        .http_servers
        .get(&server)
        .map(|s| s.connection_count())
        .unwrap_or(0)
}


/// `op_http_close` — drop a bound HTTPS server (its listener closes on drop).
#[op2(fast)]
pub(crate) fn op_http_close(state: &mut OpState, server: u32) -> bool {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let existed = match rt.http_servers.remove(&server) {
        Some(mut s) => {
            s.stream_close_all(server);
            true
        }
        None => false,
    };
    if let Some(cells) = rt.http_file_watches.remove(&server) {
        for cell in cells {
            rt.files.remove(&cell);
            rt.http_watch_seen.remove(&cell);
        }
    }
    HTTP_ADOPT_NOTIFY.notify_waiters();
    existed
}


/// `op_http_sse_new` — allocate the `String` cell that drives an SSE stream.
#[op2(fast)]
pub(crate) fn op_http_sse_new(state: &mut OpState) -> u32 {
    state
        .borrow_mut::<RuntimeState>()
        .signals
        .alloc(String::new())
}


/// `op_http_sse` — push an SSE source's current value into its `String` cell.
#[op2(fast)]
pub(crate) fn op_http_sse(
    state: &mut OpState,
    cell: u32,
    #[string] value: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    if rt.signals.get::<String>(cell).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("rt:http: cell {cell} is not an SSE source"),
        ));
    }
    rt.signals.set::<String>(cell, value);
    Ok(())
}
