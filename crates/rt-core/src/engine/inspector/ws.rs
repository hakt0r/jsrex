//! The WebSocket half of the inspector: the RFC 6455 upgrade, then a pump that
//! bridges Chrome DevTools to one deno_core inspector session.
//!
//! Frames are decoded and encoded with `rt-net`'s codec; only the transport
//! differs from the runtime's own server — this one is a plain Tokio socket, not
//! the reactor.

use std::io;
use std::sync::Arc;

use deno_core::futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use deno_core::futures::{select, FutureExt, StreamExt};
use deno_core::{
    InspectorMsg, InspectorSessionChannels, InspectorSessionKind, InspectorSessionProxy,
};
use rt_net::{
    accept_key, close_payload, encode_frame, Assembler, Incoming, WsMessage, DEFAULT_MAX_MESSAGE,
    OP_CLOSE, OP_PONG, OP_TEXT,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt, WriteHalf};
use tokio::net::TcpStream;

use super::http;
use super::Target;

const READ_CHUNK: usize = 16 * 1024;

pub async fn serve(
    mut stream: TcpStream,
    sessions: UnboundedSender<InspectorSessionProxy>,
    target: Arc<Target>,
) -> io::Result<()> {
    let Some(head) = http::read_head(&mut stream).await? else {
        return Ok(());
    };
    let Some(request) = http::Request::parse(&head) else {
        return http::write_status(&mut stream, "400 Bad Request").await;
    };
    let Some(key) = request.header("sec-websocket-key").map(str::to_string) else {
        return http::respond(stream, &request, &target).await;
    };
    if !request.is_upgrade() {
        return http::respond(stream, &request, &target).await;
    }
    upgrade(stream, &key, sessions).await
}

async fn upgrade(
    mut stream: TcpStream,
    key: &str,
    sessions: UnboundedSender<InspectorSessionProxy>,
) -> io::Result<()> {
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(key)
    );
    stream.write_all(response.as_bytes()).await?;

    let (proxy, to_inspector, from_inspector) = session_pair();
    if sessions.unbounded_send(proxy).is_err() {
        return Ok(());
    }
    pump(stream, to_inspector, from_inspector).await
}

/// One inspector session's channels: the proxy the runtime's inspector consumes,
/// the sender for frames arriving from DevTools, and the receiver for messages
/// the inspector produces for DevTools.
fn session_pair() -> (
    InspectorSessionProxy,
    UnboundedSender<String>,
    UnboundedReceiver<InspectorMsg>,
) {
    let (to_frontend, from_inspector) = mpsc::unbounded::<InspectorMsg>();
    let (to_inspector, from_frontend) = mpsc::unbounded::<String>();
    let proxy = InspectorSessionProxy {
        channels: InspectorSessionChannels::Regular {
            tx: to_frontend,
            rx: from_frontend,
        },
        kind: InspectorSessionKind::NonBlocking {
            wait_for_disconnect: false,
        },
    };
    (proxy, to_inspector, from_inspector)
}

async fn pump(
    stream: TcpStream,
    to_inspector: UnboundedSender<String>,
    mut from_inspector: UnboundedReceiver<InspectorMsg>,
) -> io::Result<()> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut state = PumpState::new();
    let mut chunk = vec![0u8; READ_CHUNK];
    loop {
        select! {
            read = reader.read(&mut chunk).fuse() => {
                let read = read?;
                if read == 0 || !on_bytes(&chunk[..read], &mut state, &mut writer, &to_inspector).await? {
                    break;
                }
            }
            message = from_inspector.next().fuse() => match message {
                Some(message) => {
                    let frame = encode_frame(OP_TEXT, true, message.content.as_bytes(), None);
                    writer.write_all(&frame).await?;
                }
                None => break,
            },
        }
    }
    Ok(())
}

struct PumpState {
    assembler: Assembler,
    inbound: Vec<u8>,
    events: Vec<Incoming>,
}

impl PumpState {
    fn new() -> Self {
        Self {
            assembler: Assembler::for_server(DEFAULT_MAX_MESSAGE),
            inbound: Vec::new(),
            events: Vec::new(),
        }
    }
}

/// Returns `false` when the peer closed or the stream is corrupt, ending the
/// pump.
async fn on_bytes(
    bytes: &[u8],
    state: &mut PumpState,
    writer: &mut WriteHalf<TcpStream>,
    to_inspector: &UnboundedSender<String>,
) -> io::Result<bool> {
    state.inbound.extend_from_slice(bytes);
    let Ok(consumed) = state.assembler.feed(&state.inbound, &mut state.events) else {
        return Ok(false);
    };
    state.inbound.drain(..consumed);
    drain_events(&mut state.events, writer, to_inspector).await
}

async fn drain_events(
    events: &mut Vec<Incoming>,
    writer: &mut WriteHalf<TcpStream>,
    to_inspector: &UnboundedSender<String>,
) -> io::Result<bool> {
    for event in events.drain(..) {
        match event {
            Incoming::Message(WsMessage::Text(text)) => {
                if to_inspector.unbounded_send(text).is_err() {
                    return Ok(false);
                }
            }
            Incoming::Message(WsMessage::Binary(_)) => {}
            Incoming::Ping(payload) => {
                let frame = encode_frame(OP_PONG, true, &payload, None);
                writer.write_all(&frame).await?;
            }
            Incoming::Pong(_) => {}
            Incoming::Close { .. } => {
                let frame = encode_frame(OP_CLOSE, true, &close_payload(None, ""), None);
                writer.write_all(&frame).await?;
                return Ok(false);
            }
        }
    }
    Ok(true)
}
