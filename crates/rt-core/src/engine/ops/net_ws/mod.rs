//! WebSocket ops (`op_net_ws_*`).
//!
//! The client is exposed through the same promise model as `fetch`: each op
//! drives the reactor itself and resolves when it is done. A connection's state
//! lives in a registry in `OpState`, keyed by the id `op_net_ws_connect` returns.
//! `rt:net`'s `WebSocket` wraps these in a signal/promise surface — never an
//! `onmessage` callback.

use std::collections::HashMap;
use std::io;
use std::rc::Rc;

use deno_core::OpState;
use rt_net::{Incoming, WsClient, WsMessage, WsSender};

use super::super::wire::{BodyBytes, Bytes};
use super::ws_slot::ClientSlot;

mod client;
mod server;
#[cfg(test)]
mod tests;

pub(crate) use self::client::{
    op_net_ws_close, op_net_ws_connect, op_net_ws_ping, op_net_ws_recv, op_net_ws_send,
};
pub(crate) use self::server::{
    op_net_ws_events, op_net_ws_server_close, op_net_ws_server_ping, op_net_ws_server_send,
    op_net_ws_upgrade,
};

/// One live client connection: the receive slot plus a sender handle that may
/// write while a receive op owns the client.
pub(crate) struct WsConnection {
    pub(crate) slot: Rc<ClientSlot<WsClient>>,
    pub(crate) sender: WsSender,
}

/// Live client connections, keyed by the id returned to JS.
#[derive(Default)]
pub(crate) struct WsRegistry {
    next: u32,
    clients: HashMap<u32, Rc<WsConnection>>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsConnectArgs {
    url: String,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsIdArgs {
    id: u32,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsSendArgs {
    id: u32,
    kind: String,
    #[serde(default)]
    data: Option<BodyBytes>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsCloseArgs {
    id: u32,
    #[serde(default)]
    code: Option<u16>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsIdReply {
    pub(crate) id: u32,
}

/// The ack returned by the send/ping/close ops.
#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsOk {
    pub(crate) ok: bool,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsUpgradeArgs {
    server: u32,
    conn: u32,
    key: String,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsConnArgs {
    server: u32,
    conn: u32,
    #[serde(default)]
    code: Option<u16>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    data: Option<BodyBytes>,
}

/// The packed frame batch returned by `op_*_ws_events`. The plaintext op also
/// carries the tick's drained requests so one call serves the whole net track
/// (the HTTPS op leaves them absent).
#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsEventsReply {
    pub(crate) events: Bytes,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) requests: Option<Bytes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) connections: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sse: Option<bool>,
}

/// One inbound event. `kind` is `text`/`binary`/`ping`/`pong`/`close`; `data`
/// carries the payload (UTF-8 for text, raw bytes otherwise).
#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct WsEventReply {
    pub(crate) kind: String,
    pub(crate) data: Bytes,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) code: Option<u16>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) reason: String,
}

pub(super) fn with_registry<R>(state: &mut OpState, f: impl FnOnce(&mut WsRegistry) -> R) -> R {
    if !state.has::<WsRegistry>() {
        state.put(WsRegistry::default());
    }
    f(state.borrow_mut::<WsRegistry>())
}

/// Copy the assembled payload into the reply. The recv buffer may hold several
/// frames while a message may span reads, and the assembler unmasks and
/// optionally inflates in place, so there is no stable arena view to expose
/// (documented copy; see docs/internals/reactivity-audit.md).
pub(super) fn event_reply(event: Incoming) -> WsEventReply {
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

/// Pack a tick's frames into one blob for JS. Layout (little-endian):
/// `u32 count`, then per event `{u32 conn, u32 kind, u32 data_len, u32 code,
/// u32 reason_len, data, reason}`. `kind` is 0 text, 1 binary, 2 ping, 3 pong,
/// 4 close; `code` is `u32::MAX` when absent. One blob replaces one serde object
/// graph per frame (CONTRACTS §4: still one drain, one batch).
pub(crate) fn pack_events(events: Vec<(u32, Incoming)>) -> WsEventsReply {
    if events.is_empty() {
        return WsEventsReply {
            events: Bytes(Vec::new()),
            requests: None,
            connections: None,
            sse: None,
        };
    }
    let payload: usize = events.iter().map(|(_, event)| event_len(event)).sum();
    let mut out = Vec::with_capacity(4 + events.len() * 20 + payload);
    out.extend_from_slice(&(events.len() as u32).to_le_bytes());
    for (conn, event) in events {
        let (kind, data, code, reason) = split_event(event);
        out.extend_from_slice(&conn.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&code.to_le_bytes());
        out.extend_from_slice(&(reason.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        out.extend_from_slice(reason.as_bytes());
    }
    WsEventsReply {
        events: Bytes(out),
        requests: None,
        connections: None,
        sse: None,
    }
}

fn event_len(event: &Incoming) -> usize {
    match event {
        Incoming::Message(message) => message.len(),
        Incoming::Ping(payload) | Incoming::Pong(payload) => payload.len(),
        Incoming::Close { reason, .. } => reason.len(),
    }
}

fn split_event(event: Incoming) -> (u32, Vec<u8>, u32, String) {
    match event {
        Incoming::Message(WsMessage::Text(text)) => (0, text.into_bytes(), u32::MAX, String::new()),
        Incoming::Message(WsMessage::Binary(bytes)) => (1, bytes, u32::MAX, String::new()),
        Incoming::Ping(payload) => (2, payload, u32::MAX, String::new()),
        Incoming::Pong(payload) => (3, payload, u32::MAX, String::new()),
        Incoming::Close { code, reason } => {
            (4, Vec::new(), code.map_or(u32::MAX, u32::from), reason)
        }
    }
}

/// Walk a client send batch: `u32 count`, then per frame `{u32 kind, u32 len,
/// payload}` where `kind` is 0 text and 1 binary.
pub(crate) fn for_each_out_frame(
    blob: &[u8],
    mut f: impl FnMut(u8, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    if blob.len() < 4 {
        return Ok(());
    }
    let count = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
    let mut pos = 4usize;
    for _ in 0..count {
        let head = blob.get(pos..pos + 8).ok_or_else(malformed_batch)?;
        let kind = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let data = blob
            .get(pos + 8..pos + 8 + len)
            .ok_or_else(malformed_batch)?;
        f(
            if kind == 1 {
                rt_net::OP_BINARY
            } else {
                rt_net::OP_TEXT
            },
            data,
        )?;
        pos += 8 + len;
    }
    Ok(())
}

fn malformed_batch() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "rt:net websocket: malformed send batch",
    )
}

fn reply(kind: &str, data: Vec<u8>) -> WsEventReply {
    WsEventReply {
        kind: kind.into(),
        data: Bytes(data),
        code: None,
        reason: String::new(),
    }
}
