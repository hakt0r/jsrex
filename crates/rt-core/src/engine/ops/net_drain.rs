use std::io;

use deno_core::op2;
use deno_core::OpState;

use super::super::super::wire::Bytes;
use super::super::super::RuntimeState;
use super::{
    finish_stream, open_stream, stream_target, unknown_server, FastReply, ResponseDescriptor,
};

/// `op_net_drain` — the requests drained for `server` since the last call, as one
/// compact binary blob. See `NetServer::drain_fast`.
#[op2]
#[serde]
pub(crate) fn op_net_drain(state: &mut OpState, server: u32) -> Result<FastReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    match rt.servers.get_mut(&server) {
        Some(server) => {
            let (connections, blob) = server.drain_fast();
            Ok(FastReply {
                connections,
                blob: Bytes(blob),
                sse: server.has_sse(),
            })
        }
        None => Err(unknown_server(server)),
    }
}

/// `op_net_submit` — apply the JS glue's compact response batch. See
/// `NetServer::submit_fast`.
#[op2(fast)]
pub(crate) fn op_net_submit(
    state: &mut OpState,
    server: u32,
    #[buffer] blob: &[u8],
) -> Result<(), io::Error> {
    match state.borrow_mut::<RuntimeState>().servers.get_mut(&server) {
        Some(server) => {
            server.submit_fast(blob);
            Ok(())
        }
        None => Err(unknown_server(server)),
    }
}

/// `op_net_respond` — the SSE/streaming fallback: submit descriptor responses in
/// dispatch order (used only for `sse(...)` and streaming body responses).
#[op2]
pub(crate) fn op_net_respond(
    state: &mut OpState,
    server: u32,
    #[serde] mut descriptors: Vec<ResponseDescriptor>,
) -> Result<(), io::Error> {
    for desc in &mut descriptors {
        if desc.stream.is_some() {
            desc.headers.push_str("transfer-encoding\0chunked\0");
        }
    }
    match state.borrow_mut::<RuntimeState>().servers.get_mut(&server) {
        Some(server) => {
            server.respond(descriptors);
            Ok(())
        }
        None => Err(unknown_server(server)),
    }
}

/// `op_net_stream_open` — allocate a single-use id for a streaming response
/// body arriving on `conn`.
#[op2(fast)]
pub(crate) fn op_net_stream_open(
    state: &mut OpState,
    server: u32,
    conn: u32,
) -> Result<u32, io::Error> {
    let rt = state.borrow::<RuntimeState>();
    if !rt.servers.contains_key(&server) {
        return Err(unknown_server(server));
    }
    Ok(open_stream(server, conn as u64))
}

/// `op_net_stream_credit` — body bytes stream `id` may accept right now, from
/// the connection's transmit queue. `u32::MAX` means the stream is gone.
#[op2(fast)]
pub(crate) fn op_net_stream_credit(state: &mut OpState, server: u32, id: u32) -> u32 {
    let rt = state.borrow::<RuntimeState>();
    let Some(conn) = stream_target(server, id) else {
        return u32::MAX;
    };
    let Some(net) = rt.servers.get(&server) else {
        return u32::MAX;
    };
    if net.cget(conn).is_none() {
        return u32::MAX;
    }
    net.stream_credit(conn).min(u32::MAX as usize - 1) as u32
}

/// `op_net_stream_write` — queue one chunk of a streaming response body. Returns
/// the accepted prefix length, or `-1` when the stream or connection is gone.
#[op2(fast)]
pub(crate) fn op_net_stream_write(
    state: &mut OpState,
    server: u32,
    id: u32,
    #[buffer] chunk: &[u8],
    done: bool,
) -> i32 {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(conn_id) = stream_target(server, id) else {
        return -1;
    };
    let credit = rt
        .servers
        .get(&server)
        .map_or(0, |net| net.stream_credit(conn_id));
    let Some(net) = rt.servers.get_mut(&server) else {
        finish_stream(server, id);
        return -1;
    };
    let Some(mut conn) = net.ctake(conn_id) else {
        finish_stream(server, id);
        return -1;
    };
    let accepted = credit.min(chunk.len());
    let terminal = done && accepted == chunk.len();
    let frame = chunk_frame(&chunk[..accepted], terminal);
    let result = net.push_parts(&mut conn, &[&frame]);
    net.cput(conn_id, conn);
    if result.is_err() {
        net.close_conn(conn_id);
        finish_stream(server, id);
        return -1;
    }
    net.flush_conn(conn_id);
    if terminal {
        finish_stream(server, id);
    }
    accepted as i32
}

/// `op_net_stream_cancel` — abort a streaming response body and free its id.
#[op2(fast)]
pub(crate) fn op_net_stream_cancel(state: &mut OpState, server: u32, id: u32) {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(conn) = stream_target(server, id) else {
        return;
    };
    finish_stream(server, id);
    if let Some(net) = rt.servers.get_mut(&server) {
        net.close_conn(conn);
    }
}

fn chunk_frame(data: &[u8], end: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    if !data.is_empty() {
        out.extend_from_slice(format!("{:x}\r\n", data.len()).as_bytes());
        out.extend_from_slice(data);
        out.extend_from_slice(b"\r\n");
    }
    if end {
        out.extend_from_slice(b"0\r\n\r\n");
    }
    out
}
