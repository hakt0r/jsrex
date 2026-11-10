//! Outbound frames for the HTTP/2 client: the request HEADERS/DATA and the
//! control replies (SETTINGS ACK, WINDOW_UPDATE). Request DATA is flow-controlled
//! against the connection and stream send windows; blocked bytes wait until a
//! `WINDOW_UPDATE` arrives.

use super::H2Client;
use crate::http2::frame;

impl H2Client {
    /// Encode and emit the active request: HEADERS, then DATA unless empty.
    pub fn send_request(&mut self) -> std::io::Result<()> {
        let Some(stream) = self.active.as_mut() else {
            return Ok(());
        };
        if stream.sent {
            return Ok(());
        }
        stream.sent = true;
        let id = stream.id;
        let Some(request) = stream.request.take() else {
            return Ok(());
        };
        let block = self.encoder.encode(&request.fields)?;
        self.write_headers(id, &block, request.body.is_empty());
        if !request.body.is_empty() {
            self.write_data(id, &request.body, true);
        }
        Ok(())
    }

    pub fn write_settings_ack(&mut self) {
        frame::write_frame(frame::SETTINGS, frame::ACK, 0, &[], &mut self.out);
    }

    /// Acknowledge consumed response-body bytes so the peer's send window reopens.
    pub fn ack_data(&mut self, n: usize) {
        let Some(id) = self.active.as_ref().map(|stream| stream.id) else {
            return;
        };
        if n == 0 {
            return;
        }
        let inc = (n as u32).to_be_bytes();
        frame::write_frame(frame::WINDOW_UPDATE, 0, 0, &inc, &mut self.out);
        frame::write_frame(frame::WINDOW_UPDATE, 0, id, &inc, &mut self.out);
    }

    /// Resend flow-blocked DATA after a `WINDOW_UPDATE`.
    pub fn flush_pending(&mut self) {
        let Some(stream) = self.active.as_mut() else {
            return;
        };
        if stream.pending.is_empty() {
            return;
        }
        let data = std::mem::take(&mut stream.pending);
        let end = stream.pending_end;
        let id = stream.id;
        self.write_data(id, &data, end);
    }

    fn write_headers(&mut self, id: u32, block: &[u8], end_stream: bool) {
        let max = self.peer.max_frame as usize;
        if block.len() <= max {
            let flags = frame::END_HEADERS | frame::end_flag(end_stream);
            frame::write_frame(frame::HEADERS, flags, id, block, &mut self.out);
            return;
        }
        let (first, rest) = block.split_at(max);
        frame::write_frame(
            frame::HEADERS,
            frame::end_flag(end_stream),
            id,
            first,
            &mut self.out,
        );
        let mut chunks = rest.chunks(max).peekable();
        while let Some(chunk) = chunks.next() {
            let flags = if chunks.peek().is_none() {
                frame::END_HEADERS
            } else {
                0
            };
            frame::write_frame(frame::CONTINUATION, flags, id, chunk, &mut self.out);
        }
    }

    fn write_data(&mut self, id: u32, data: &[u8], end_stream: bool) {
        let max = self.peer.max_frame as usize;
        let Some(stream) = self.active.as_mut() else {
            return;
        };
        let mut off = 0;
        while off < data.len() {
            let room = self
                .conn_send
                .available()
                .min(stream.send_window.available())
                .min(max);
            if room == 0 {
                break;
            }
            let n = room.min(data.len() - off);
            let flags = if off + n == data.len() {
                frame::end_flag(end_stream)
            } else {
                0
            };
            frame::write_frame(frame::DATA, flags, id, &data[off..off + n], &mut self.out);
            self.conn_send.spend(n);
            stream.send_window.spend(n);
            off += n;
        }
        if off < data.len() {
            stream.pending.extend_from_slice(&data[off..]);
            stream.pending_end = end_stream;
        }
    }
}
