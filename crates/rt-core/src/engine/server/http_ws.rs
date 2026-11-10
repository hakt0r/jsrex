//! Engine ops for `wss://` and the HTTPS WebSocket upgrade (`op_http_ws_*`).
//!
//! These are the `op_http_*` handlers the `jsrex_http` extension registers. They
//! are thin `#[op2]` wrappers over `rt-http`'s TLS WebSocket API
//! ([`rt_http::ws_connect`], [`rt_http::WsClient`], [`rt_http::Server`]) and are
//! re-exported through [`crate::engine::ops::http`] so the extension list names
//! them like every other `op_http_*`. The client's live connections live in the
//! `OpState`, keyed by the id `op_http_ws_connect` returns.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;

use deno_core::op2;
use deno_core::OpState;
use rt_net::{Incoming, WsMessage};

use crate::engine::ops::http::unknown_http_server;
use crate::engine::ops::net_ws::{
    for_each_out_frame, pack_events, WsEventReply, WsEventsReply, WsIdReply, WsOk,
};
use crate::engine::ops::ws_slot::ClientSlot;
use crate::engine::wire::{BodyBytes, Bytes};
use crate::engine::RuntimeState;

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpWsConnectArgs {
    url: String,
    #[serde(rename = "caCert", default)]
    ca_cert: Option<String>,
    #[serde(default)]
    address: Option<String>,
    #[serde(rename = "serverName", default)]
    server_name: Option<String>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpWsIdArgs {
    id: u32,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpWsSendArgs {
    id: u32,
    kind: String,
    #[serde(default)]
    data: Option<BodyBytes>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpWsCloseArgs {
    id: u32,
    #[serde(default)]
    code: Option<u16>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpWsUpgradeArgs {
    server: u32,
    conn: u32,
    key: String,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct HttpWsConnArgs {
    server: u32,
    conn: u32,
    #[serde(default)]
    code: Option<u16>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    data: Option<BodyBytes>,
}

/// Live `wss://` client connections, keyed by the id returned to JS.
#[derive(Default)]
pub(crate) struct HttpWsRegistry {
    next: u32,
    clients: HashMap<u32, Rc<ClientSlot<rt_http::WsClient>>>,
}

/// `op_http_ws_connect` — open a `wss://` client and complete the RFC 6455
/// handshake over TLS (the peer name comes from the URL host, or `serverName`).
#[op2]
#[serde]
pub(crate) async fn op_http_ws_connect(
    state: Rc<RefCell<OpState>>,
    #[serde] args: HttpWsConnectArgs,
) -> Result<WsIdReply, io::Error> {
    let reactor = {
        let state = state.borrow();
        Arc::clone(&state.borrow::<RuntimeState>().reactor)
    };
    let config = match args.ca_cert {
        Some(pem) => rt_http::client_config_with_ca_pem_http1(pem.as_bytes())?,
        None => rt_http::client_config_http1(),
    };
    let addr = match args.address.as_deref() {
        Some(addr) => Some(addr.parse::<SocketAddr>().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("rt:http websocket: bad address {addr:?}"),
            )
        })?),
        None => None,
    };
    let client = rt_http::ws_connect(
        &reactor,
        config,
        &args.url,
        addr,
        args.server_name.as_deref(),
    )
    .await?;
    let cancel = client.cancel_token();
    let mut state = state.borrow_mut();
    let id = ws_registry(&mut state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        registry
            .clients
            .insert(id, ClientSlot::new(client, reactor, cancel));
        id
    });
    Ok(WsIdReply { id })
}

/// `op_http_ws_recv` — await the next event on a `wss://` connection.
#[op2]
#[serde]
pub(crate) async fn op_http_ws_recv(
    state: Rc<RefCell<OpState>>,
    #[serde] args: HttpWsIdArgs,
) -> Result<WsEventReply, io::Error> {
    let slot = slot_of(&state, args.id)?;
    if slot.is_closed() {
        return Ok(close_reply());
    }
    let mut client = slot.take()?;
    let event = client.recv().await;
    let closed = client.is_closed();
    let cancelled = slot.is_closed();
    slot.put(client);
    if cancelled {
        return Ok(close_reply());
    }
    match event {
        Ok(event) => Ok(event_reply(event)),
        Err(_) if closed => Ok(close_reply()),
        Err(error) => Err(error),
    }
}

/// `op_http_ws_send` — send a text or binary message over TLS.
#[op2]
#[serde]
pub(crate) async fn op_http_ws_send(
    state: Rc<RefCell<OpState>>,
    #[serde] args: HttpWsSendArgs,
) -> Result<WsOk, io::Error> {
    let data = args.data.map(|b| b.0).unwrap_or_default();
    let slot = slot_of(&state, args.id)?;
    let mut client = slot.take()?;
    let result = if args.kind == "binary" {
        client.send_binary(&data).await
    } else {
        match std::str::from_utf8(&data) {
            Ok(text) => client.send_text(text).await,
            Err(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:http websocket: text is not UTF-8",
            )),
        }
    };
    slot.put(client);
    result.map(|()| WsOk { ok: true })
}

/// `op_http_ws_ping` — send a ping control frame over TLS.
#[op2]
#[serde]
pub(crate) async fn op_http_ws_ping(
    state: Rc<RefCell<OpState>>,
    #[serde] args: HttpWsSendArgs,
) -> Result<WsOk, io::Error> {
    let data = args.data.map(|b| b.0).unwrap_or_default();
    let slot = slot_of(&state, args.id)?;
    let mut client = slot.take()?;
    let result = client.send_ping(&data).await;
    slot.put(client);
    result.map(|()| WsOk { ok: true })
}

/// `op_http_ws_close` — send a close frame and drop the connection.
#[op2]
#[serde]
pub(crate) async fn op_http_ws_close(
    state: Rc<RefCell<OpState>>,
    #[serde] args: HttpWsCloseArgs,
) -> Result<WsOk, io::Error> {
    let slot = slot_of(&state, args.id)?;
    if slot.is_closed() {
        return Ok(WsOk { ok: true });
    }
    slot.begin_close();
    let Some(mut client) = slot.take_after_release().await else {
        remove_client(&state, args.id);
        return Ok(WsOk { ok: true });
    };
    let reason = args.reason.unwrap_or_default();
    let result = client.close(args.code, &reason).await;
    remove_client(&state, args.id);
    result.map(|()| WsOk { ok: true })
}

/// `op_http_ws_upgrade` — accept a WebSocket upgrade on an HTTPS `serve`
/// connection: answer `101` with `key`'s accept value and switch to frame mode.
#[op2]
#[serde]
pub(crate) fn op_http_ws_upgrade(
    state: &mut OpState,
    #[serde] args: HttpWsUpgradeArgs,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&args.server) else {
        return Err(unknown_http_server(args.server));
    };
    server.ws_upgrade(args.conn as u64, &args.key, None)
}

/// `op_http_ws_events` — the frames decoded for an HTTPS `server` since the last
/// call, as one packed blob (the batch-per-drain seam).
#[op2]
#[serde]
pub(crate) fn op_http_ws_events(
    state: &mut OpState,
    server: u32,
) -> Result<WsEventsReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.http_servers.get_mut(&server) else {
        return Err(unknown_http_server(server));
    };
    let events = server
        .take_ws_events()
        .into_iter()
        .map(|(conn, event)| (conn as u32, event))
        .collect();
    Ok(pack_events(events))
}

/// `op_http_ws_server_send` — send a packed batch of frames over TLS (a fast
/// positional call). A send that loses the peer-close race is dropped: the close
/// event is the authoritative signal.
#[op2(fast)]
pub(crate) fn op_http_ws_server_send(
    state: &mut OpState,
    server: u32,
    conn: u32,
    #[buffer] blob: &[u8],
) -> Result<(), io::Error> {
    let server = server_mut(state, server)?;
    for_each_out_frame(blob, |opcode, payload| {
        let kind = if opcode == rt_net::OP_BINARY {
            "binary"
        } else {
            "text"
        };
        let _ = server.ws_queue(conn as u64, kind, payload);
        Ok(())
    })?;
    let _ = server.ws_flush(conn as u64);
    Ok(())
}

/// `op_http_ws_server_ping` — send an HTTPS server-side ping control frame.
#[op2]
#[serde]
pub(crate) fn op_http_ws_server_ping(
    state: &mut OpState,
    #[serde] args: HttpWsConnArgs,
) -> Result<WsOk, io::Error> {
    let data = args.data.map(|b| b.0).unwrap_or_default();
    let server = server_mut(state, args.server)?;
    server
        .ws_ping(args.conn as u64, &data)
        .map(|()| WsOk { ok: true })
}

/// `op_http_ws_server_close` — send an HTTPS server-side close frame.
#[op2]
#[serde]
pub(crate) fn op_http_ws_server_close(
    state: &mut OpState,
    #[serde] args: HttpWsConnArgs,
) -> Result<WsOk, io::Error> {
    let reason = args.reason.unwrap_or_default();
    let server = server_mut(state, args.server)?;
    server
        .ws_close(args.conn as u64, args.code, &reason)
        .map(|()| WsOk { ok: true })
}

fn ws_registry<R>(state: &mut OpState, f: impl FnOnce(&mut HttpWsRegistry) -> R) -> R {
    if !state.has::<HttpWsRegistry>() {
        state.put(HttpWsRegistry::default());
    }
    f(state.borrow_mut::<HttpWsRegistry>())
}

fn slot_of(state: &RefCell<OpState>, id: u32) -> io::Result<Rc<ClientSlot<rt_http::WsClient>>> {
    let state = state.borrow();
    let registry = state.borrow::<HttpWsRegistry>();
    registry.clients.get(&id).cloned().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("rt:http: unknown websocket {id}"),
        )
    })
}

fn remove_client(state: &RefCell<OpState>, id: u32) {
    let mut state = state.borrow_mut();
    ws_registry(&mut state, |registry| {
        registry.clients.remove(&id);
    });
}

fn server_mut(state: &mut OpState, id: u32) -> Result<&mut rt_http::Server, io::Error> {
    state
        .borrow_mut::<RuntimeState>()
        .http_servers
        .get_mut(&id)
        .ok_or_else(|| unknown_http_server(id))
}

fn event_reply(event: Incoming) -> WsEventReply {
    match event {
        Incoming::Message(WsMessage::Text(text)) => reply("text", text.into_bytes()),
        Incoming::Message(WsMessage::Binary(bytes)) => reply("binary", bytes),
        Incoming::Ping(payload) => reply("ping", payload),
        Incoming::Pong(payload) => reply("pong", payload),
        Incoming::Close { code, reason } => WsEventReply {
            kind: "close".into(),
            data: Bytes(Vec::new()),
            code,
            reason,
        },
    }
}

fn reply(kind: &str, data: Vec<u8>) -> WsEventReply {
    WsEventReply {
        kind: kind.into(),
        data: Bytes(data),
        code: None,
        reason: String::new(),
    }
}

fn close_reply() -> WsEventReply {
    reply("close", Vec::new())
}
