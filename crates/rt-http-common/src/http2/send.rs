//! Outbound frames for the HTTP/2 server: response HEADERS/DATA, SSE DATA, and
//! the control replies (SETTINGS ACK, WINDOW_UPDATE). DATA is flow-controlled
//! against the connection and stream send windows; blocked bytes wait in the
//! stream until a `WINDOW_UPDATE` arrives.

use rt_net::ServerSentEvent;

use super::conn::{H2Server, HeadCache};
use super::frame;

impl H2Server {
    /// Send a response head (and, unless `sse`, its body). An SSE response keeps
    /// the stream open so later frames can be pushed to it.
    pub fn send_response(
        &mut self,
        id: u32,
        status: u16,
        headers: &[(String, String)],
        body: &[u8],
        sse: bool,
    ) {
        if !self.prepare_head(status, headers) {
            return;
        }
        let end = body.is_empty() && !sse;
        self.write_cached_head(id, end);
        if sse {
            self.sessions.insert(id);
            return;
        }
        if !body.is_empty() {
            self.write_data(id, body, true);
        }
        if self
            .streams
            .get(&id)
            .is_none_or(|stream| stream.pending.is_empty())
        {
            self.streams.remove(&id);
        }
    }

    /// Send a streaming response head: HEADERS without END_STREAM; the stream
    /// stays open for DATA until the producer ends it.
    pub fn send_stream_head(&mut self, id: u32, status: u16, headers: &[(String, String)]) {
        if !self.prepare_head(status, headers) {
            return;
        }
        self.write_cached_head(id, false);
    }

    /// How many response-body bytes the peer can take on `id` now, or `None`
    /// when the stream is gone (reset or ended).
    pub fn stream_credit(&self, id: u32) -> Option<usize> {
        let stream = self.streams.get(&id)?;
        Some(
            self.conn_send
                .available()
                .min(stream.send_window.available()),
        )
    }

    /// Write a streaming DATA chunk, never buffering more than the peer's flow
    /// control window allows. Returns the accepted prefix length, or `None` when
    /// the stream is gone (reset or already ended).
    pub fn write_stream_data(&mut self, id: u32, data: &[u8], end: bool) -> Option<usize> {
        let stream_avail = self.streams.get(&id)?.send_window.available();
        let allow = self.conn_send.available().min(stream_avail).min(data.len());
        let max = self.peer.max_frame as usize;
        let mut off = 0;
        while off < allow {
            let stream_avail = self.streams.get(&id)?.send_window.available();
            let room = self.conn_send.available().min(stream_avail).min(max);
            if room == 0 {
                break;
            }
            let take = room.min(allow - off);
            frame::write_frame(frame::DATA, 0, id, &data[off..off + take], &mut self.out);
            self.conn_send.spend(take);
            if let Some(stream) = self.streams.get_mut(&id) {
                stream.send_window.spend(take);
            }
            off += take;
        }
        if end && off == data.len() {
            frame::write_frame(frame::DATA, frame::END_STREAM, id, &[], &mut self.out);
            self.streams.remove(&id);
        }
        Some(off)
    }

    /// Abort a response stream: RST_STREAM and forget it. A no-op for a stream
    /// that already ended.
    pub fn reset_stream(&mut self, id: u32) {
        if self.streams.remove(&id).is_some() {
            frame::write_rst(id, frame::CANCEL, &mut self.out);
        }
        self.sessions.remove(&id);
    }

    /// Push one SSE event frame to every open stream on this connection.
    pub fn send_frame_all(&mut self, ev: &ServerSentEvent) {
        let mut buf = vec![0u8; ev.encoded_len()];
        let wrote = ev.write_to(&mut buf);
        buf.truncate(wrote);
        let ids: Vec<u32> = self.sessions.iter().copied().collect();
        for id in ids {
            self.write_data(id, &buf, false);
        }
    }

    /// Refresh the cached response head when `status`/`headers` changed.
    fn prepare_head(&mut self, status: u16, headers: &[(String, String)]) -> bool {
        if self
            .head_cache
            .as_ref()
            .is_some_and(|cache| cache.status == status && cache.headers == headers)
        {
            return true;
        }
        let Some(block) = self.encode_head(status, headers) else {
            return false;
        };
        self.head_cache = Some(HeadCache {
            status,
            headers: headers.to_vec(),
            block,
        });
        true
    }

    fn encode_head(&mut self, status: u16, headers: &[(String, String)]) -> Option<Vec<u8>> {
        let mut fields = Vec::with_capacity(headers.len() + 1);
        fields.push((b":status".to_vec(), status.to_string().into_bytes()));
        for (name, value) in headers {
            // RFC 9113 §8.2: field names are lowercase and connection-specific
            // fields are forbidden. A proxied origin speaks HTTP/1.1 and sends
            // canonical case plus `connection`, so normalize here.
            let name = name.to_ascii_lowercase();
            if is_connection_specific(&name) {
                continue;
            }
            fields.push((name.into_bytes(), value.as_bytes().to_vec()));
        }
        self.encoder.encode(&fields).ok()
    }

    fn write_cached_head(&mut self, id: u32, end_stream: bool) {
        let max = self.peer.max_frame as usize;
        let Some(cache) = self.head_cache.as_ref() else {
            return;
        };
        write_headers(&mut self.out, max, id, &cache.block, end_stream);
    }

    pub fn write_settings_ack(&mut self) {
        frame::write_frame(frame::SETTINGS, frame::ACK, 0, &[], &mut self.out);
    }

    /// Acknowledge consumed request-body bytes so the peer's send window reopens.
    pub fn ack_data(&mut self, id: u32, n: usize) {
        if n == 0 {
            return;
        }
        let inc = (n as u32).to_be_bytes();
        frame::write_frame(frame::WINDOW_UPDATE, 0, 0, &inc, &mut self.out);
        if self.streams.contains_key(&id) {
            frame::write_frame(frame::WINDOW_UPDATE, 0, id, &inc, &mut self.out);
        }
    }

    /// Acknowledge request-body bytes pulled by JS. The stream-level update is
    /// sent while the request stream is still open.
    pub fn ack_request(&mut self, id: u32, n: usize) {
        self.ack_data(id, n);
    }

    /// Resend a stream's flow-blocked DATA after a `WINDOW_UPDATE`.
    pub fn flush_stream(&mut self, id: u32) {
        if id == 0 {
            let ids: Vec<u32> = self
                .streams
                .iter()
                .filter(|(_, stream)| !stream.pending.is_empty())
                .map(|(id, _)| *id)
                .collect();
            for id in ids {
                self.flush_stream(id);
            }
            return;
        }
        let (pending, end) = {
            let Some(stream) = self.streams.get_mut(&id) else {
                return;
            };
            if stream.pending.is_empty() {
                return;
            }
            (std::mem::take(&mut stream.pending), stream.pending_end)
        };
        self.write_data(id, &pending, end);
    }

    fn write_data(&mut self, id: u32, data: &[u8], end_stream: bool) {
        let max = self.peer.max_frame as usize;
        let Some(stream) = self.streams.get_mut(&id) else {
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

fn is_connection_specific(name: &str) -> bool {
    matches!(
        name,
        "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade" | "te"
    )
}

fn write_headers(out: &mut Vec<u8>, max: usize, id: u32, block: &[u8], end_stream: bool) {
    if block.len() <= max {
        let flags = frame::END_HEADERS | frame::end_flag(end_stream);
        frame::write_frame(frame::HEADERS, flags, id, block, out);
        return;
    }
    let (first, rest) = block.split_at(max);
    frame::write_frame(frame::HEADERS, frame::end_flag(end_stream), id, first, out);
    let mut chunks = rest.chunks(max).peekable();
    while let Some(chunk) = chunks.next() {
        let flags = if chunks.peek().is_none() {
            frame::END_HEADERS
        } else {
            0
        };
        frame::write_frame(frame::CONTINUATION, flags, id, chunk, out);
    }
}
