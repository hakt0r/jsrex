use std::io;

use rt_net::{
    append_message, close_payload, encode_frame, frame_len, max_frame_payload, write_frame,
    Incoming, OP_CLOSE, OP_PING, OP_PONG,
};

use super::{ConnState, NetServer, OpenTx, WsSub};
use crate::engine::ops::net_ws::for_each_out_frame;

impl NetServer {
    /// Accept a WebSocket upgrade on `cid`: enqueue `101 Switching Protocols`
    /// with `key`'s computed accept value and switch the connection to frame I/O.
    pub(crate) fn ws_upgrade(&mut self, cid: u64, key: &str) -> io::Result<()> {
        let Some(mut conn) = self.ctake(cid) else {
            return Err(unknown_conn(cid));
        };
        let result = self.accept_upgrade(&mut conn, key);
        self.cput(cid, conn);
        if result.is_ok() {
            self.flush_ws(cid);
        }
        result
    }

    /// Send a packed batch of frames (JS enqueues one tick's echoes into one
    /// call). Returns `false` when the transmit pool cannot take the whole batch
    /// right now, so JS keeps it queued and retries next tick instead of losing
    /// frames or aborting the tick.
    pub(crate) fn ws_send_batch(&mut self, cid: u64, blob: &[u8]) -> io::Result<bool> {
        let Some(mut conn) = self.ctake(cid) else {
            return Ok(true);
        };
        let need = batch_len(blob, self.tx_slot);
        let room = conn
            .open_tx
            .as_ref()
            .map_or(0, |o| self.tx_slot - o.used as usize)
            + self.tx_free.len() * self.tx_slot;
        let result = if need > room {
            Ok(false)
        } else {
            for_each_out_frame(blob, |opcode, payload| {
                self.ws_emit(&mut conn, opcode, payload)
            })
            .map(|()| true)
        };
        self.cput(cid, conn);
        if matches!(result, Ok(true)) {
            self.flush_ws(cid);
        }
        result
    }

    /// Flush a connection's queued frames now and drop the tick-level dirty
    /// marker it just satisfied, so the tick does not flush it a second time.
    fn flush_ws(&mut self, cid: u64) {
        self.flush_conn(cid);
        if let Some(pos) = self.dirty.iter().rposition(|id| *id == cid) {
            self.dirty.remove(pos);
        }
    }

    /// Send a ping control frame.
    pub(crate) fn ws_ping(&mut self, cid: u64, data: &[u8]) -> io::Result<()> {
        self.ws_frame(cid, OP_PING, data)
    }

    /// Send a close frame; the connection closes once its output drains.
    pub(crate) fn ws_close(&mut self, cid: u64, code: Option<u16>, reason: &str) -> io::Result<()> {
        let payload = close_payload(code, reason);
        if let Some(ws) = self.cget_mut(cid).and_then(|c| c.ws.as_mut()) {
            ws.close_sent = true;
        }
        if let Some(conn) = self.cget_mut(cid) {
            conn.close_after_flush = true;
        }
        self.ws_frame(cid, OP_CLOSE, &payload)
    }

    /// Drain the frames decoded since the last call, paired with their connection.
    pub(crate) fn take_ws_events(&mut self) -> Vec<(u64, Incoming)> {
        std::mem::take(&mut self.ws_events)
    }

    /// Feed inbound bytes to an upgraded connection's frame assembler, holding any
    /// partial trailing frame until the rest arrives. When no partial frame is
    /// pending the common case parses the receive slot in place; only an
    /// incomplete tail is copied into the stitch buffer.
    pub(crate) fn feed_ws(&mut self, conn: &mut ConnState, bytes: &[u8]) {
        let mut events = std::mem::take(&mut self.ws_scratch);
        events.clear();
        let failed = match conn.ws.as_mut() {
            Some(ws) if ws.inbuf.is_empty() => match ws.asm.feed(bytes, &mut events) {
                Ok(consumed) => {
                    if consumed < bytes.len() {
                        ws.inbuf.extend_from_slice(&bytes[consumed..]);
                    }
                    false
                }
                Err(_) => true,
            },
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

    fn accept_upgrade(&mut self, conn: &mut ConnState, key: &str) -> io::Result<()> {
        let mut response = rt_net::Response::websocket();
        rt_net::accept_headers_with(&mut response, key, None);
        let head = response.to_vec();
        self.push_parts(conn, &[&head])?;
        conn.keep_alive = true;
        conn.close_after_flush = false;
        conn.ws = Some(WsSub::new());
        self.dirty.push(conn.id);
        Ok(())
    }

    fn dispatch_ws_event(&mut self, conn: &mut ConnState, event: Incoming) {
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

    fn echo_close(&mut self, conn: &mut ConnState) {
        if !conn.ws.as_ref().is_some_and(|ws| ws.close_sent) {
            if let Some(ws) = conn.ws.as_mut() {
                ws.close_sent = true;
            }
            let frame = close_payload(Some(1000), "");
            let _ = self.ws_emit(conn, OP_CLOSE, &frame);
        }
        conn.close_after_flush = true;
    }

    fn fail_ws(&mut self, conn: &mut ConnState) {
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

    fn ws_frame(&mut self, cid: u64, opcode: u8, payload: &[u8]) -> io::Result<()> {
        let Some(mut conn) = self.ctake(cid) else {
            return Err(unknown_conn(cid));
        };
        let result = self.ws_emit(&mut conn, opcode, payload);
        self.cput(cid, conn);
        if result.is_ok() {
            self.flush_ws(cid);
        }
        result
    }

    /// Encode a server frame (never masked) and append it to `conn`'s segments.
    /// A message larger than one transmit slot is split into RFC 6455 continuation
    /// frames (`push_parts` packs the fragments across slots); control frames are
    /// never fragmented.
    fn ws_emit(&mut self, conn: &mut ConnState, opcode: u8, payload: &[u8]) -> io::Result<()> {
        if write_open_frame(self, conn, opcode, payload) {
            self.dirty.push(conn.id);
            return Ok(());
        }
        let mut frame = std::mem::take(&mut self.out_scratch);
        frame.clear();
        if opcode & 0x08 != 0 {
            frame.extend_from_slice(&encode_frame(opcode, true, payload, None));
        } else {
            let max = max_frame_payload(self.tx_slot);
            append_message(&mut frame, opcode, payload, max);
        }
        let result = self.push_parts(conn, &[&frame]);
        self.out_scratch = frame;
        if result.is_ok() {
            self.dirty.push(conn.id);
        }
        result
    }
}

/// Encode one whole frame straight into the connection's open transmit slot —
/// header and payload in one copy, no intermediate `Vec`. Returns `false` when
/// the frame does not fit one slot (the caller fragments it instead).
fn write_open_frame(net: &mut NetServer, conn: &mut ConnState, opcode: u8, payload: &[u8]) -> bool {
    let need = frame_len(payload.len(), false);
    if need > net.tx_slot {
        return false;
    }
    let room = conn
        .open_tx
        .as_ref()
        .map_or(net.tx_slot, |o| net.tx_slot - o.used as usize);
    if conn.open_tx.is_some() && room < need {
        net.close_open_tx(conn);
    }
    if conn.open_tx.is_none() {
        let Some(slot) = net.alloc_tx() else {
            return false;
        };
        conn.open_tx = Some(OpenTx { slot, used: 0 });
    }
    let Some(open) = conn.open_tx.as_ref() else {
        return false;
    };
    let (slot, used) = (open.slot, open.used as usize);
    let written = net.write_slot(slot, used, |dst| {
        write_frame(opcode, true, payload, None, dst)
    });
    if let Some(open) = conn.open_tx.as_mut() {
        open.used += written as u32;
    }
    if conn
        .open_tx
        .as_ref()
        .is_some_and(|o| o.used as usize == net.tx_slot)
    {
        net.close_open_tx(conn);
    }
    true
}

/// Upper bound on the bytes `blob` would occupy on the wire, including the
/// extra header of each fragment a message larger than one slot needs.
fn batch_len(blob: &[u8], slot: usize) -> usize {
    if blob.len() < 4 {
        return 0;
    }
    let count = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
    let mut pos = 4usize;
    let mut total = 0usize;
    for _ in 0..count {
        let Some(head) = blob.get(pos..pos + 8) else {
            break;
        };
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        total += wire_len(len, slot);
        pos += 8 + len;
    }
    total
}

fn wire_len(payload: usize, slot: usize) -> usize {
    let max = max_frame_payload(slot).max(1);
    let mut remaining = payload;
    let mut total = 0usize;
    loop {
        let n = remaining.min(max);
        total += frame_len(n, false);
        remaining -= n;
        if remaining == 0 {
            return total;
        }
    }
}

fn unknown_conn(cid: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net: no connection {cid}"),
    )
}
