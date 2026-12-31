use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::Arc;

use deno_core::op2;
use deno_core::OpState;
use rt_net::WsClient;

use super::super::super::wire::Bytes;
use super::super::super::RuntimeState;
use super::super::ws_slot::ClientSlot;
use super::{
    event_reply, with_registry, WsCloseArgs, WsConnectArgs, WsConnection, WsEventReply, WsIdArgs,
    WsIdReply, WsOk, WsRegistry, WsSendArgs,
};

/// `op_net_ws_connect` — open a client WebSocket and complete the handshake.
#[op2]
#[serde]
pub(crate) async fn op_net_ws_connect(
    state: Rc<RefCell<OpState>>,
    #[serde] args: WsConnectArgs,
) -> Result<WsIdReply, io::Error> {
    let reactor = reactor_of(&state);
    let client = WsClient::connect(&reactor, &args.url).await?;
    let sender = client.sender();
    let cancel = client.cancel_token();
    let mut state = state.borrow_mut();
    let id = with_registry(&mut state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        let slot = ClientSlot::new(client, reactor, cancel);
        registry
            .clients
            .insert(id, Rc::new(WsConnection { slot, sender }));
        id
    });
    Ok(WsIdReply { id })
}

/// `op_net_ws_recv` — await the next event on a connection (promise per event).
#[op2]
#[serde]
pub(crate) async fn op_net_ws_recv(
    state: Rc<RefCell<OpState>>,
    #[serde] args: WsIdArgs,
) -> Result<WsEventReply, io::Error> {
    let connection = connection_of(&state, args.id)?;
    let slot = &connection.slot;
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

/// `op_net_ws_send` — send a text or binary message.
#[op2]
#[serde]
pub(crate) async fn op_net_ws_send(
    state: Rc<RefCell<OpState>>,
    #[serde] args: WsSendArgs,
) -> Result<WsOk, io::Error> {
    let data = args.data.map(|b| b.0).unwrap_or_default();
    let connection = connection_of(&state, args.id)?;
    let result = if args.kind == "binary" {
        connection.sender.send_binary(&data).await
    } else {
        match std::str::from_utf8(&data) {
            Ok(text) => connection.sender.send_text(text).await,
            Err(_) => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:net websocket: text is not UTF-8",
            )),
        }
    };
    result.map(|()| WsOk { ok: true })
}

/// `op_net_ws_ping` — send a ping control frame.
#[op2]
#[serde]
pub(crate) async fn op_net_ws_ping(
    state: Rc<RefCell<OpState>>,
    #[serde] args: WsSendArgs,
) -> Result<WsOk, io::Error> {
    let data = args.data.map(|b| b.0).unwrap_or_default();
    let connection = connection_of(&state, args.id)?;
    connection
        .sender
        .send_ping(&data)
        .await
        .map(|()| WsOk { ok: true })
}

/// `op_net_ws_close` — send a close frame and drop the connection.
#[op2]
#[serde]
pub(crate) async fn op_net_ws_close(
    state: Rc<RefCell<OpState>>,
    #[serde] args: WsCloseArgs,
) -> Result<WsOk, io::Error> {
    let connection = connection_of(&state, args.id)?;
    let slot = &connection.slot;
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

fn close_reply() -> WsEventReply {
    WsEventReply {
        kind: "close".into(),
        data: Bytes(Vec::new()),
        code: None,
        reason: String::new(),
    }
}

fn reactor_of(state: &RefCell<OpState>) -> Arc<rt_ring::Reactor> {
    Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor)
}

fn connection_of(
    state: &RefCell<OpState>,
    id: u32,
) -> io::Result<Rc<WsConnection>> {
    let state = state.borrow();
    let registry = state.borrow::<WsRegistry>();
    registry.clients.get(&id).cloned().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("rt:net: unknown websocket {id}"),
        )
    })
}

fn remove_client(state: &RefCell<OpState>, id: u32) {
    let mut state = state.borrow_mut();
    with_registry(&mut state, |registry| {
        registry.clients.remove(&id);
    });
}
