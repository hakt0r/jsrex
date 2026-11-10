use std::io;

use deno_core::op2;
use deno_core::OpState;

use super::super::super::server::NetServer;
use super::super::super::RuntimeState;
use super::super::net::unknown_server;
use super::{pack_events, WsConnArgs, WsEventsReply, WsOk, WsUpgradeArgs};
use crate::engine::wire::Bytes;

/// `op_net_ws_upgrade` — accept a WebSocket upgrade on a `serve()` connection:
/// answer `101` with `key`'s accept value and switch it to frame mode.
///
/// `permessage-deflate` is not negotiated: for the short messages WebSockets
/// carry, per-message compression costs several microseconds and saves nothing,
/// and declining it lets the sender write frames straight into the transmit slot.
#[op2]
#[serde]
pub(crate) fn op_net_ws_upgrade(
    state: &mut OpState,
    #[serde] args: WsUpgradeArgs,
) -> Result<(), io::Error> {
    let server = server_mut(state, args.server)?;
    server.ws_upgrade(args.conn as u64, &args.key)
}

/// `op_net_ws_events` — the frames decoded for `server` since the last call, as
/// one packed blob (the batch-per-drain delivery seam). The same call drains the
/// tick's requests, so the net track crosses into native once per tick.
#[op2]
#[serde]
pub(crate) fn op_net_ws_events(
    state: &mut OpState,
    server: u32,
) -> Result<WsEventsReply, io::Error> {
    let server = server_mut(state, server)?;
    let events = server
        .take_ws_events()
        .into_iter()
        .map(|(conn, event)| (conn as u32, event))
        .collect();
    let (connections, requests) = server.drain_fast();
    let sse = server.has_sse();
    let mut reply = pack_events(events);
    reply.requests = Some(Bytes(requests));
    reply.connections = Some(connections);
    reply.sse = Some(sse);
    Ok(reply)
}

/// `op_net_ws_server_send` — send a packed batch of frames (a fast positional
/// call: no per-message serde object graph). `false` asks JS to keep the batch
/// queued and retry on a later tick (transmit-pool pressure).
#[op2(fast)]
pub(crate) fn op_net_ws_server_send(
    state: &mut OpState,
    server: u32,
    conn: u32,
    #[buffer] blob: &[u8],
) -> Result<bool, io::Error> {
    server_mut(state, server)?.ws_send_batch(conn as u64, blob)
}

/// `op_net_ws_server_ping` — send a server-side ping control frame.
#[op2]
#[serde]
pub(crate) fn op_net_ws_server_ping(
    state: &mut OpState,
    #[serde] args: WsConnArgs,
) -> Result<WsOk, io::Error> {
    let data = args.data.map(|b| b.0).unwrap_or_default();
    let server = server_mut(state, args.server)?;
    server
        .ws_ping(args.conn as u64, &data)
        .map(|()| WsOk { ok: true })
}

/// `op_net_ws_server_close` — send a server-side close frame.
#[op2]
#[serde]
pub(crate) fn op_net_ws_server_close(
    state: &mut OpState,
    #[serde] args: WsConnArgs,
) -> Result<WsOk, io::Error> {
    let reason = args.reason.unwrap_or_default();
    let server = server_mut(state, args.server)?;
    server
        .ws_close(args.conn as u64, args.code, &reason)
        .map(|()| WsOk { ok: true })
}

fn server_mut(state: &mut OpState, id: u32) -> Result<&mut NetServer, io::Error> {
    state
        .borrow_mut::<RuntimeState>()
        .servers
        .get_mut(&id)
        .ok_or_else(|| unknown_server(id))
}
