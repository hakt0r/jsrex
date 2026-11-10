//! WebSocket upgrade and frame I/O for the HTTPS server.
//!
//! A handler upgrades a request by asking the server to answer `101 Switching
//! Protocols` for the request's `Sec-WebSocket-Key`; the connection then speaks
//! RFC 6455 frames over the *same* TLS transport, under the same batch-per-drain
//! tick as HTTP. Decoded frames are staged per tick and drained by
//! [`Server::take_ws_events`] — never delivered one callback at a time. The frame
//! codec is `rt-net`'s ([`rt_net::Assembler`], [`rt_net::encode_frame`]); only the
//! transport differs.

use std::io;
use std::sync::Arc;

use rt_net::{
    append_message, append_message_rsv1, close_payload, permessage_deflate, Incoming,
    PerMessageDeflate, OP_BINARY, OP_CLOSE, OP_PING, OP_PONG, OP_TEXT,
};

use super::tx::{trim_scratch, write_plaintext};
use super::{Conn, ConnId, Server, StagedRequest, WsSub};

/// Raw frame bytes buffered for one connection before its peer is treated as
/// hostile. A legal message is bounded by the assembler; this leaves header slack.
const MAX_WS_INBUF: usize = rt_net::DEFAULT_MAX_MESSAGE + 64 * 1024;
/// Batch buffer kept resident between outbound frames.
const WS_OUT_RETAIN: usize = 64 * 1024;

impl Server {
    /// Accept a WebSocket upgrade on `cid`: enqueue `101 Switching Protocols` with
    /// `key`'s computed accept value and switch the connection to frame I/O.
    pub fn ws_upgrade(
        &mut self,
        cid: ConnId,
        key: &str,
        deflate: Option<PerMessageDeflate>,
    ) -> io::Result<()> {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Err(unknown_conn(cid));
        };
        self.take_pending_for(cid);
        let result = self.accept_upgrade(&mut conn, key, deflate.as_ref());
        if result.is_ok() {
            conn.ws = Some(WsSub::new(deflate.is_some()));
        }
        self.conns.insert(cid, conn);
        self.flush_conn(cid)?;
        result
    }

    /// Send an application message, text or binary.
    pub fn ws_send(&mut self, cid: ConnId, kind: &str, data: &[u8]) -> io::Result<()> {
        self.ws_queue(cid, kind, data)?;
        self.ws_flush(cid)
    }

    /// Queue an application message without touching the transport; a following
    /// [`ws_flush`](Self::ws_flush) sends every queued frame for the connection in
    /// one TLS write. This is the batched send the engine op uses per tick.
    pub fn ws_queue(&mut self, cid: ConnId, kind: &str, data: &[u8]) -> io::Result<()> {
        let opcode = if kind == "binary" { OP_BINARY } else { OP_TEXT };
        self.ws_queue_frame(cid, opcode, data)
    }

    /// Flush the frames queued for `cid` and submit their ciphertext.
    pub fn ws_flush(&mut self, cid: ConnId) -> io::Result<()> {
        let batch = std::mem::take(&mut self.ws_out);
        let result = match self.conns.get_mut(&cid) {
            Some(conn) => super::tx::write_plaintext(conn, &batch),
            None => Err(unknown_conn(cid)),
        };
        self.ws_out = batch;
        self.ws_out.clear();
        trim_scratch(&mut self.ws_out, WS_OUT_RETAIN);
        result?;
        self.flush_conn(cid)
    }

    /// Send a ping control frame.
    pub fn ws_ping(&mut self, cid: ConnId, data: &[u8]) -> io::Result<()> {
        self.ws_frame(cid, OP_PING, data)
    }

    /// Send a close frame; the connection closes once its output drains.
    pub fn ws_close(&mut self, cid: ConnId, code: Option<u16>, reason: &str) -> io::Result<()> {
        let payload = close_payload(code, reason);
        if let Some(ws) = self.conns.get_mut(&cid).and_then(|c| c.ws.as_mut()) {
            ws.close_sent = true;
        }
        if let Some(conn) = self.conns.get_mut(&cid) {
            conn.close_after_flush = true;
        }
        self.ws_frame(cid, OP_CLOSE, &payload)
    }

    /// Drain the frames decoded since the last call, paired with their connection.
    pub fn take_ws_events(&mut self) -> Vec<(ConnId, Incoming)> {
        std::mem::take(&mut self.ws_events)
    }

    /// Feed inbound plaintext to an upgraded connection's frame assembler, holding
    /// any partial trailing frame until the rest arrives.
    pub(crate) fn consume_ws(
        &mut self,
        conn: &mut Conn,
        arena: rt_ring::ArenaId,
        base: usize,
        len: usize,
    ) {
        let (arena, base) = self.plain.locate(arena, base);
        let reactor = Arc::clone(&self.reactor);
        let arena = reactor.arena(arena);
        let bytes = &arena[base..base + len];
        self.feed_ws(conn, bytes);
    }

    fn feed_ws(&mut self, conn: &mut Conn, bytes: &[u8]) {
        let mut events = std::mem::take(&mut self.ws_scratch);
        events.clear();
        let failed = match conn.ws.as_mut() {
            Some(ws) if ws.inbuf.len().saturating_add(bytes.len()) > MAX_WS_INBUF => true,
            Some(ws) => {
                ws.inbuf.extend_from_slice(bytes);
                match ws.asm.feed(&ws.inbuf, &mut events) {
                    Ok(consumed) => {
                        ws.inbuf.drain(..consumed);
                        false
                    }
                    Err(_) => true,
                }
            }
            None => false,
        };
        if failed {
            self.fail_ws(conn);
        }
        for event in events.drain(..) {
            self.dispatch_ws_event(conn, event);
        }
        self.ws_scratch = events;
    }

    fn dispatch_ws_event(&mut self, conn: &mut Conn, event: Incoming) {
        match &event {
            Incoming::Ping(payload) => {
                let payload = payload.clone();
                let _ = self.ws_emit(conn, OP_PONG, &payload);
            }
            Incoming::Close { .. } => self.echo_close(conn),
            Incoming::Pong(_) | Incoming::Message(_) => {}
        }
        self.ws_events.push((conn.id, event));
    }

    fn echo_close(&mut self, conn: &mut Conn) {
        if !conn.ws.as_ref().is_some_and(|ws| ws.close_sent) {
            if let Some(ws) = conn.ws.as_mut() {
                ws.close_sent = true;
            }
            let frame = close_payload(Some(1000), "");
            let _ = self.ws_emit(conn, OP_CLOSE, &frame);
        }
        conn.close_after_flush = true;
    }

    fn fail_ws(&mut self, conn: &mut Conn) {
        if let Some(ws) = conn.ws.as_mut() {
            ws.close_sent = true;
        }
        let frame = close_payload(Some(1002), "");
        let _ = self.ws_emit(conn, OP_CLOSE, &frame);
        conn.close_after_flush = true;
        self.ws_events.push((
            conn.id,
            Incoming::Close {
                code: Some(1002),
                reason: "protocol error".into(),
            },
        ));
    }

    /// An upgrade (WebSocket or raw tunnel) answers itself; drop its staged
    /// entry so it is neither dispatched again nor counted by `respond`.
    pub(crate) fn take_pending_for(&mut self, cid: ConnId) {
        let _ = self.take_pending_request(cid);
    }

    /// Remove and return the staged request a tunnel must replay upstream: the
    /// HTTP parser consumed its head, so a raw splice would otherwise reach the
    /// upstream without it.
    pub(crate) fn take_pending_request(&mut self, cid: ConnId) -> Option<StagedRequest> {
        let i = self.pending_conns.iter().position(|c| *c == cid)?;
        self.pending_conns.remove(i);
        self.pending_stream.remove(i);
        Some(self.pending.remove(i))
    }

    fn accept_upgrade(
        &mut self,
        conn: &mut Conn,
        key: &str,
        deflate: Option<&PerMessageDeflate>,
    ) -> io::Result<()> {
        let mut response = rt_net::Response::websocket();
        rt_net::accept_headers_with(&mut response, key, deflate);
        self.enqueue_response(conn, &response)
    }

    fn ws_frame(&mut self, cid: ConnId, opcode: u8, payload: &[u8]) -> io::Result<()> {
        self.ws_queue_frame(cid, opcode, payload)?;
        self.ws_flush(cid)
    }

    fn ws_queue_frame(&mut self, cid: ConnId, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let Some(conn) = self.conns.get_mut(&cid) else {
            return Err(unknown_conn(cid));
        };
        let deflate = conn.ws.as_ref().is_some_and(|ws| ws.deflate);
        append_ws_frame(&mut self.ws_out, opcode, payload, deflate)
    }

    /// Queue a control frame on a connection already held by the pump, through
    /// the shared batch buffer; the tick's flush sends it.
    fn ws_emit(&mut self, conn: &mut Conn, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let deflate = conn.ws.as_ref().is_some_and(|ws| ws.deflate);
        let mut batch = std::mem::take(&mut self.ws_out);
        let result = append_ws_frame(&mut batch, opcode, payload, deflate)
            .and_then(|()| write_plaintext(conn, &batch));
        self.ws_out = batch;
        self.ws_out.clear();
        trim_scratch(&mut self.ws_out, WS_OUT_RETAIN);
        if result.is_ok() {
            self.mark_output(conn);
        }
        result
    }
}

/// Append a server frame (never masked) to the batch as one message.
fn append_ws_frame(out: &mut Vec<u8>, opcode: u8, payload: &[u8], deflate: bool) -> io::Result<()> {
    if opcode & 0x08 != 0 {
        append_message(out, opcode, payload, usize::MAX);
        return Ok(());
    }
    if deflate {
        let compressed = permessage_deflate::compress(payload).map_err(to_io)?;
        append_message_rsv1(out, opcode, &compressed, usize::MAX, true);
        return Ok(());
    }
    append_message(out, opcode, payload, usize::MAX);
    Ok(())
}

fn unknown_conn(cid: ConnId) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt-http: no connection {cid}"),
    )
}

fn to_io(error: rt_net::WsError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}
