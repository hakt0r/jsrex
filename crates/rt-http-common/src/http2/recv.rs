//! Inbound HEADERS/DATA handling: turn frames into staged requests. A single
//! DATA frame that ends its stream is staged as a zero-copy `Body::Range` into
//! the arena; anything else is stitched into an owned copy.

use std::io;

use super::conn::{proto, H2Server};
use super::frame;
use super::settings;
use super::stream::{Body, ReadyRequest, RequestEvent, Stream};

/// The body a streamed request must accumulate before its head is dispatched.
/// Smaller bodies stay on the buffered path (preserving trailers and zero-copy).
const H2_STREAM_THRESHOLD: usize = 16 * 1024;

impl H2Server {
    pub fn recv_headers(&mut self, head: frame::Header, payload: &[u8]) -> io::Result<()> {
        let fragment = header_fragment(head.flags, payload)?;
        let end_stream = head.flags & frame::END_STREAM != 0;
        if head.flags & frame::END_HEADERS != 0 {
            return self.finish_headers(head.stream_id, fragment, end_stream);
        }
        self.header_block.clear();
        self.header_block.extend_from_slice(fragment);
        self.continuation = Some(head.stream_id);
        self.continuation_end = end_stream;
        Ok(())
    }

    pub fn recv_continuation(
        &mut self,
        head: frame::Header,
        payload: &[u8],
    ) -> io::Result<()> {
        let Some(id) = self.continuation else {
            return Err(proto("CONTINUATION without HEADERS"));
        };
        if head.stream_id != id {
            return Err(proto("CONTINUATION stream mismatch"));
        }
        self.header_block.extend_from_slice(payload);
        if head.flags & frame::END_HEADERS == 0 {
            return Ok(());
        }
        self.continuation = None;
        let block = std::mem::take(&mut self.header_block);
        self.finish_headers(id, &block, self.continuation_end)
    }

    fn finish_headers(&mut self, id: u32, block: &[u8], end_stream: bool) -> io::Result<()> {
        self.decoder.decode(block, &mut self.decoded)?;
        if self.streams.contains_key(&id) {
            let trailers = trailer_fields(&mut self.decoded)?;
            return self.recv_trailers(id, trailers, end_stream);
        }
        let (method, target, headers) = split_fields(&mut self.decoded);
        self.accept_stream(id, method, target, headers, end_stream)
    }

    fn accept_stream(
        &mut self,
        id: u32,
        method: String,
        target: String,
        headers: Vec<(String, String)>,
        end_stream: bool,
    ) -> io::Result<()> {
        if id == 0 || id % 2 == 0 {
            return Err(proto("client opened an invalid stream id"));
        }
        if id <= self.last_stream_id {
            return Err(proto("stream id did not increase"));
        }
        if self.streams.len() >= settings::SERVER_MAX_CONCURRENT_STREAMS as usize {
            self.refuse_stream(id);
            return Ok(());
        }
        let window = self.peer.initial_window;
        self.note_stream(id);
        self.streams
            .insert(id, Stream::new(method, target, headers, window));
        if end_stream {
            self.finish_stream(id);
        }
        Ok(())
    }

    /// A second HEADERS block on an open stream is request trailers. It must end
    /// the stream and carry no pseudo-headers; the body already staged stays put.
    fn recv_trailers(
        &mut self,
        id: u32,
        trailers: Vec<(String, String)>,
        end_stream: bool,
    ) -> io::Result<()> {
        if !end_stream {
            return Err(proto("trailing HEADERS without END_STREAM"));
        }
        if self.streams.get(&id).is_none_or(|s| s.complete) {
            return Err(proto("HEADERS after END_STREAM"));
        }
        let streaming = self.streams.get(&id).is_some_and(|s| s.head_sent);
        if let Some(stream) = self.streams.get_mut(&id) {
            stream.trailers = trailers;
            stream.complete |= streaming;
        }
        if streaming {
            self.events.push(RequestEvent::End { id });
        } else {
            self.finish_stream(id);
        }
        Ok(())
    }

    pub fn recv_data(
        &mut self,
        head: frame::Header,
        payload: &[u8],
        start: usize,
        arena: bool,
    ) -> io::Result<()> {
        let (data, pad_field) = data_payload(head.flags, payload)?;
        let end = head.flags & frame::END_STREAM != 0;
        let flow_len = head.len as usize;
        let off = start + frame::HEADER_LEN + pad_field;
        let Some(stream) = self.streams.get_mut(&head.stream_id) else {
            self.ack_data(head.stream_id, flow_len);
            return Ok(());
        };
        if stream.complete {
            return Ok(());
        }
        stream.unacked += flow_len;

        if stream.head_sent {
            let id = head.stream_id;
            let data = (!data.is_empty()).then(|| data.to_vec());
            let done = end;
            if done {
                stream.complete = true;
            }
            let unacked = std::mem::take(&mut stream.unacked);
            self.ack_data(id, unacked);
            if let Some(data) = data {
                self.events.push(RequestEvent::Data { id, data });
            }
            if done {
                self.events.push(RequestEvent::End { id });
            }
            return Ok(());
        }

        let replacement = match &stream.body {
            Body::Owned(_) => None,
            Body::Empty if arena && end => Some(Body::Range {
                off,
                len: data.len(),
            }),
            _ => Some(Body::Owned(data.to_vec())),
        };
        match replacement {
            None => {
                if let Body::Owned(v) = &mut stream.body {
                    v.extend_from_slice(data);
                }
            }
            Some(body) => stream.body = body,
        }
        let unacked = std::mem::take(&mut stream.unacked);
        self.ack_data(head.stream_id, unacked);
        if end {
            self.finish_stream(head.stream_id);
        }
        Ok(())
    }

    fn finish_stream(&mut self, id: u32) {
        let Some(stream) = self.streams.get_mut(&id) else {
            return;
        };
        if stream.complete {
            return;
        }
        stream.complete = true;
        let unacked = std::mem::take(&mut stream.unacked);
        let body = std::mem::replace(&mut stream.body, Body::Empty);
        self.ready.push(ReadyRequest {
            id,
            method: std::mem::take(&mut stream.method),
            target: std::mem::take(&mut stream.target),
            headers: std::mem::take(&mut stream.headers),
            trailers: std::mem::take(&mut stream.trailers),
            body,
        });
        self.ack_data(id, unacked);
    }

    /// Dispatch heads for requests whose body did not end in this read. Any body
    /// bytes already buffered become the first `Data` event.
    pub fn flush_pending_heads(&mut self) {
        let mut heads = Vec::new();
        for (id, stream) in self.streams.iter_mut() {
            if stream.complete || stream.head_sent {
                continue;
            }
            let body_len = match &stream.body {
                Body::Owned(bytes) => bytes.len(),
                _ => 0,
            };
            if body_len < H2_STREAM_THRESHOLD {
                continue;
            }
            stream.head_sent = true;
            let body = std::mem::replace(&mut stream.body, Body::Empty);
            let data = match body {
                Body::Empty => None,
                Body::Owned(v) => (!v.is_empty()).then_some(v),
                Body::Range { .. } => None,
            };
            heads.push((
                *id,
                ReadyRequest {
                    id: *id,
                    method: std::mem::take(&mut stream.method),
                    target: std::mem::take(&mut stream.target),
                    headers: std::mem::take(&mut stream.headers),
                    trailers: Vec::new(),
                    body: Body::Empty,
                },
                data,
            ));
        }
        for (id, head, data) in heads {
            self.events.push(RequestEvent::Head(head));
            if let Some(data) = data {
                self.events.push(RequestEvent::Data { id, data });
            }
        }
    }
}

/// Split decoded HPACK fields into `(method, target, headers)`, dropping the
/// request pseudo-headers and mapping `:authority` to `host` (the HTTP/1.1
/// equivalent).
fn split_fields(fields: &mut Vec<(Vec<u8>, Vec<u8>)>) -> (String, String, Vec<(String, String)>) {
    let mut method = String::new();
    let mut target = String::new();
    let mut headers = Vec::with_capacity(fields.len());
    for (name, value) in fields.drain(..) {
        let name = into_string(name);
        let value = into_string(value);
        match name.as_str() {
            ":method" => method = value,
            ":path" => target = value,
            ":authority" => headers.push(("host".to_string(), value)),
            ":scheme" | ":status" => {}
            _ => headers.push((name, value)),
        }
    }
    if target.is_empty() {
        target = "/".to_string();
    }
    (method, target, headers)
}

fn trailer_fields(fields: &mut Vec<(Vec<u8>, Vec<u8>)>) -> io::Result<Vec<(String, String)>> {
    let mut out = Vec::with_capacity(fields.len());
    for (name, value) in fields.drain(..) {
        if name.first() == Some(&b':') {
            return Err(proto("pseudo-header in trailers"));
        }
        out.push((into_string(name), into_string(value)));
    }
    Ok(out)
}

fn into_string(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    }
}

pub fn data_payload(flags: u8, payload: &[u8]) -> io::Result<(&[u8], usize)> {
    if flags & frame::PADDED == 0 {
        return Ok((payload, 0));
    }
    let Some((&pad, rest)) = payload.split_first() else {
        return Err(proto("padded DATA with empty payload"));
    };
    let pad = pad as usize;
    if pad > rest.len() {
        return Err(proto("DATA padding exceeds payload"));
    }
    Ok((&rest[..rest.len() - pad], 1))
}

pub fn header_fragment(flags: u8, payload: &[u8]) -> io::Result<&[u8]> {
    let mut fragment = payload;
    let mut pad = 0;
    if flags & frame::PADDED != 0 {
        let Some((&p, rest)) = fragment.split_first() else {
            return Err(proto("padded HEADERS with empty payload"));
        };
        pad = p as usize;
        fragment = rest;
    }
    if flags & frame::PRIORITY_FLAG != 0 {
        if fragment.len() < 5 {
            return Err(proto("HEADERS priority section truncated"));
        }
        fragment = &fragment[5..];
    }
    if pad > fragment.len() {
        return Err(proto("HEADERS padding exceeds payload"));
    }
    Ok(&fragment[..fragment.len() - pad])
}
