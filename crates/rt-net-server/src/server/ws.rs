//! WebSocket connections on the HTTP/1.1 server.
//!
//! A handler accepts an upgrade by returning [`Response::websocket`](crate::Response::websocket).
//! On the next tick the server validates the request, answers `101` with the
//! computed `Sec-WebSocket-Accept`, and switches the connection to frame I/O. From
//! then on the connection's reads feed a per-connection
//! [`Assembler`](crate::ws::Assembler); every decoded message and control frame is
//! queued for the application via [`take_ws_events`](Server::take_ws_events), and
//! the application writes with [`ws_send`](Server::ws_send) and friends.
//!
//! Pings are answered with a pong automatically; a close is echoed and then the
//! connection is closed once its output drains. All of it rides the existing
//! batch-per-drain tick — no per-frame callback.

use std::io;

use rt_net_common::ws::{
    append_message, append_message_rsv1, close_payload, encode_frame, max_frame_payload,
    permessage_deflate, Incoming, WsError, WsMessage, DEFAULT_MAX_MESSAGE, OP_BINARY, OP_CLOSE,
    OP_PING, OP_PONG, OP_TEXT,
};

use super::{ConnId, ConnState, Handler, Server, TickReport, WsState};

/// Most bytes one connection may buffer for an un-sent WebSocket message.
const WS_OUT_MAX: usize = 8 * 1024 * 1024;
/// Capacity the queue is shrunk back to once it has drained.
pub(super) const WS_OUT_KEEP: usize = 64 * 1024;

impl<H: Handler> Server<H> {
    /// Drain the WebSocket events (messages and control frames) observed since the
    /// last call, in arrival order, paired with the connection they came from.
    pub fn take_ws_events(&mut self) -> Vec<(ConnId, Incoming)> {
        std::mem::take(&mut self.ws_events)
    }

    /// Whether `cid`'s connection has been upgraded to a WebSocket.
    pub fn is_websocket(&self, cid: ConnId) -> bool {
        self.conns.get(&cid).is_some_and(|c| c.ws.is_some())
    }

    /// Send a message to an upgraded connection.
    pub fn ws_send(&mut self, cid: ConnId, msg: &WsMessage) -> io::Result<()> {
        self.ws_frame(cid, msg.opcode(), msg.as_bytes())
    }

    /// Send a text message to an upgraded connection.
    pub fn ws_send_text(&mut self, cid: ConnId, text: &str) -> io::Result<()> {
        self.ws_frame(cid, OP_TEXT, text.as_bytes())
    }

    /// Send a binary message to an upgraded connection.
    pub fn ws_send_binary(&mut self, cid: ConnId, bytes: &[u8]) -> io::Result<()> {
        self.ws_frame(cid, OP_BINARY, bytes)
    }

    /// Send a ping control frame.
    pub fn ws_ping(&mut self, cid: ConnId, payload: &[u8]) -> io::Result<()> {
        self.ws_frame(cid, OP_PING, payload)
    }

    /// Send a close control frame; the connection closes once it drains.
    pub fn ws_close(&mut self, cid: ConnId, code: Option<u16>, reason: &str) -> io::Result<()> {
        let frame = close_payload(code, reason);
        self.ws_frame(cid, OP_CLOSE, &frame)
    }

    /// Mark `conn` as upgraded with the negotiated compression state.
    pub(super) fn begin_ws(&mut self, conn: &mut ConnState, deflate: bool) {
        conn.ws = Some(WsState::new(DEFAULT_MAX_MESSAGE, deflate));
    }

    /// Feed inbound bytes to an upgraded connection's frame assembler.
    pub(super) fn feed_ws(
        &mut self,
        conn: &mut ConnState,
        bytes: &[u8],
        report: &mut TickReport,
    ) -> io::Result<()> {
        let mut events = std::mem::take(&mut self.ws_scratch);
        events.clear();
        let parsed = match conn.ws.as_mut() {
            Some(ws) => ws.asm.feed(bytes, &mut events),
            None => {
                self.ws_scratch = events;
                return Ok(());
            }
        };
        if parsed.is_err() {
            self.ws_scratch = events;
            return self.fail_ws(conn, report);
        }
        for event in events.drain(..) {
            self.dispatch_ws_event(conn, event, report)?;
        }
        self.ws_scratch = events;
        Ok(())
    }

    fn dispatch_ws_event(
        &mut self,
        conn: &mut ConnState,
        event: Incoming,
        report: &mut TickReport,
    ) -> io::Result<()> {
        match &event {
            Incoming::Ping(payload) => {
                let payload = payload.clone();
                if self.enqueue_ws(conn, OP_PONG, &payload).is_err() {
                    conn.close_after_flush = true;
                }
            }
            Incoming::Close { .. } => {
                self.echo_close(conn, report);
            }
            Incoming::Pong(_) | Incoming::Message(_) => {}
        }
        self.ws_events.push((conn.id, event));
        Ok(())
    }

    fn echo_close(&mut self, conn: &mut ConnState, report: &mut TickReport) {
        let already_sent = conn.ws.as_ref().is_some_and(|ws| ws.close_sent);
        if !already_sent {
            if let Some(ws) = conn.ws.as_mut() {
                ws.close_sent = true;
            }
            let frame = close_payload(Some(1000), "");
            let _ = self.enqueue_ws(conn, OP_CLOSE, &frame);
        }
        conn.close_after_flush = true;
        report.events += 1;
    }

    fn fail_ws(&mut self, conn: &mut ConnState, report: &mut TickReport) -> io::Result<()> {
        if let Some(ws) = conn.ws.as_mut() {
            ws.close_sent = true;
        }
        let frame = close_payload(Some(1002), "");
        let _ = self.enqueue_ws(conn, OP_CLOSE, &frame);
        conn.close_after_flush = true;
        report.errors += 1;
        self.ws_events.push((
            conn.id,
            Incoming::Close {
                code: Some(1002),
                reason: "protocol error".into(),
            },
        ));
        Ok(())
    }

    fn ws_frame(&mut self, cid: ConnId, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("rt-net: no connection {cid}"),
            ));
        };
        let result = self.enqueue_ws(&mut conn, opcode, payload);
        self.conns.insert(cid, conn);
        result
    }

    /// Encode a server frame (never masked) into `conn`'s WebSocket queue and
    /// pump it into transmit slots. A message larger than one slot is split into
    /// RFC 6455 continuation frames, so `send` works for any size. Control
    /// frames are never fragmented.
    fn enqueue_ws(&mut self, conn: &mut ConnState, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let deflate = conn.ws.as_ref().is_some_and(|ws| ws.deflate);
        if opcode & 0x08 != 0 {
            conn.ws_out
                .extend_from_slice(&encode_frame(opcode, true, payload, None));
        } else if conn.ws_out.len() - conn.ws_out_pos + payload.len() > WS_OUT_MAX {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-net: websocket output queue is full",
            ));
        } else if deflate {
            let compressed = permessage_deflate::compress(payload).map_err(to_io)?;
            let max = max_frame_payload(self.tx.slot_size());
            append_message_rsv1(&mut conn.ws_out, opcode, &compressed, max, true);
        } else {
            let max = max_frame_payload(self.tx.slot_size());
            append_message(&mut conn.ws_out, opcode, payload, max);
        }
        self.pump_conn(conn)
    }
}

fn to_io(error: WsError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}
