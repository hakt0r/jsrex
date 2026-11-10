use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use rt_net::reason_phrase;
use rt_ring::Reactor;

use super::dispatch::{SimpleResponse, Slot};
use super::types::{ResponseDescriptor, StagedRequest};
use super::{ConnId, Server};

// Wire format built by `js/rt/http/flush.js`: u32 count, then a kind byte per
// slot, in dispatch order. A deferred slot carries nothing else; a response
// carries its status/flags, cell and stream ids, three length-prefixed blobs,
// and an optional bodyRef.
const KIND_DEFERRED: u8 = 0;
const KIND_RESPONSE: u8 = 1;
const KIND_ABSENT: u8 = 2;

const FLAG_SSE: u8 = 1;
const FLAG_BODY_REF: u8 = 2;
const FLAG_SSE_CELL: u8 = 4;
const FLAG_STREAM: u8 = 8;

impl Server {
    /// Decode one response batch and apply it. The common HTTP/1.1 response is
    /// serialized straight from `batch` into the transmit arena; only the exotic
    /// slots build an owned [`ResponseDescriptor`]. Returns the external-arena
    /// ids whose bodyRef was materialized, so the caller can drop its V8 pin.
    pub fn respond_wire(&mut self, batch: &[u8]) -> io::Result<Vec<u32>> {
        let mut decoder = Decoder::new(batch);
        let count = decoder.count()?;
        let reactor = Arc::clone(&self.reactor);
        let mut released = Vec::new();
        let mut slots = Vec::with_capacity(count);
        for _ in 0..count {
            slots.push(decoder.slot(&reactor, &mut released)?);
        }
        self.apply_slots(count, slots);
        Ok(released)
    }

    pub(crate) fn apply_simple(
        &mut self,
        cid: ConnId,
        req: &StagedRequest,
        response: SimpleResponse<'_>,
        touched: &mut Vec<ConnId>,
    ) {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return;
        };
        let keep = req.keep_alive && !conn.close_after_flush;
        if !keep {
            conn.close_after_flush = true;
        }
        let head_only = req.is_head;
        let (flags, need) = head_len(
            response.status,
            response.headers,
            response.body,
            head_only,
            keep,
        );
        if need >= super::ktls::KTLS_SWITCH_BYTES {
            conn.ktls_wanted = true;
        }
        let fill = |out: &mut [u8]| {
            write_wire(
                out,
                response.status,
                response.headers,
                response.body,
                head_only,
                keep,
                &flags,
            )
        };
        if self.enqueue_prepared(&mut conn, need, fill).is_err() {
            conn.close_after_flush = true;
        }
        self.conns.insert(cid, conn);
        touched.push(cid);
    }
}

struct Decoder<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn count(&mut self) -> io::Result<usize> {
        let count = self.u32()? as usize;
        if count > self.bytes.len() {
            return Err(bad_batch());
        }
        Ok(count)
    }

    fn slot(&mut self, reactor: &Reactor, released: &mut Vec<u32>) -> io::Result<Slot<'a>> {
        match self.u8()? {
            KIND_DEFERRED => Ok(Slot::Deferred),
            KIND_ABSENT => Ok(Slot::Absent),
            KIND_RESPONSE => self.response(reactor, released),
            _ => Err(bad_batch()),
        }
    }

    fn response(&mut self, reactor: &Reactor, released: &mut Vec<u32>) -> io::Result<Slot<'a>> {
        let status = self.u16()?;
        let flags = self.u8()?;
        let sse = flags & FLAG_SSE != 0;
        let sse_cell_value = self.u32()?;
        let stream_value = self.u32()?;
        let sse_cell = present(flags & FLAG_SSE_CELL != 0, sse_cell_value);
        let stream = present(flags & FLAG_STREAM != 0, stream_value);
        let header_bytes = self.blob()?;
        let body_bytes = self.blob()?;
        let path_bytes = self.blob()?;
        let body_ref = self.body_ref(flags)?;
        let headers = text(header_bytes)?;
        if simple(sse, flags, path_bytes) {
            return Ok(Slot::Simple(SimpleResponse {
                status,
                headers,
                body: body_bytes,
            }));
        }
        let file = file_path(path_bytes)?;
        let body = descriptor_body(reactor, &file, body_ref, body_bytes, released)?;
        let sse_cell = if sse { sse_cell } else { stream.or(sse_cell) };
        Ok(Slot::Descriptor {
            descriptor: ResponseDescriptor {
                status,
                headers: owned_headers(headers),
                body,
                sse,
                sse_cell,
            },
            file,
        })
    }

    fn body_ref(&mut self, flags: u8) -> io::Result<Option<u32>> {
        if flags & FLAG_BODY_REF == 0 {
            return Ok(None);
        }
        let arena = self.u32()?;
        let _ = self.u32()?;
        let _ = self.u32()?;
        Ok(Some(arena))
    }

    fn take(&mut self, len: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(bad_batch)?;
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> io::Result<u16> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> io::Result<u32> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn blob(&mut self) -> io::Result<&'a [u8]> {
        let len = self.u32()? as usize;
        self.take(len)
    }
}

fn simple(sse: bool, flags: u8, path: &[u8]) -> bool {
    !sse && flags & (FLAG_STREAM | FLAG_SSE_CELL | FLAG_BODY_REF) == 0 && path.is_empty()
}

fn descriptor_body(
    reactor: &Reactor,
    file: &Option<PathBuf>,
    body_ref: Option<u32>,
    bytes: &[u8],
    released: &mut Vec<u32>,
) -> io::Result<Vec<u8>> {
    if file.is_some() {
        return Ok(Vec::new());
    }
    match body_ref {
        Some(arena) => materialize(reactor, arena, released),
        None => Ok(bytes.to_vec()),
    }
}

fn materialize(reactor: &Reactor, arena: u32, released: &mut Vec<u32>) -> io::Result<Vec<u8>> {
    let bytes = reactor
        .external_bytes(arena)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "rt:http: unknown external body"))?;
    reactor.unregister_external(arena);
    released.push(arena);
    Ok(bytes)
}

pub(crate) fn owned_headers(blob: &str) -> Vec<(String, String)> {
    header_pairs(blob)
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn file_path(bytes: &[u8]) -> io::Result<Option<PathBuf>> {
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some(PathBuf::from(text(bytes)?)))
}

fn text(bytes: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(bytes).map_err(|_| bad_batch())
}

fn present(flag: bool, value: u32) -> Option<u32> {
    flag.then_some(value)
}

fn bad_batch() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "rt:http: malformed response batch",
    )
}

pub(crate) fn header_pairs(blob: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = blob;
    std::iter::from_fn(move || {
        let name_end = rest.find('\0')?;
        let name = &rest[..name_end];
        let after = &rest[name_end + 1..];
        let value_end = after.find('\0')?;
        let value = &after[..value_end];
        rest = &after[value_end + 1..];
        Some((name, value))
    })
}

pub(crate) struct HeadFlags {
    length: bool,
    transfer: bool,
    connection: bool,
}

fn auto_length(status: u16, flags: &HeadFlags) -> bool {
    status >= 200 && !flags.length && !flags.transfer
}

fn connection_line(keep_alive: bool) -> &'static [u8] {
    if keep_alive {
        b"connection: keep-alive\r\n"
    } else {
        b"connection: close\r\n"
    }
}

/// The head's framing flags and its exact serialized length, in one pass over
/// the packed headers: the writer must know the size before it claims arena
/// space, and both need the same scan.
pub(crate) fn head_len(
    status: u16,
    headers: &str,
    body: &[u8],
    head_only: bool,
    keep_alive: bool,
) -> (HeadFlags, usize) {
    let mut flags = HeadFlags {
        length: false,
        transfer: false,
        connection: false,
    };
    let mut n = "HTTP/1.1 ".len() + uint_len(status as u64) + 1 + reason_phrase(status).len() + 2;
    for (name, value) in header_pairs(headers) {
        flags.length |= name.eq_ignore_ascii_case("content-length");
        flags.transfer |= name.eq_ignore_ascii_case("transfer-encoding");
        flags.connection |= name.eq_ignore_ascii_case("connection");
        n += name.len() + 2 + value.len() + 2;
    }
    if auto_length(status, &flags) {
        n += "content-length: ".len() + uint_len(body.len() as u64) + 2;
    }
    if !flags.connection {
        n += connection_line(keep_alive).len();
    }
    (flags, n + 2 + if head_only { 0 } else { body.len() })
}

pub(crate) fn write_wire(
    out: &mut [u8],
    status: u16,
    headers: &str,
    body: &[u8],
    head_only: bool,
    keep_alive: bool,
    flags: &HeadFlags,
) -> usize {
    let mut w = Wire::new(out);
    w.put(b"HTTP/1.1 ");
    w.put_uint(status as u64);
    w.put(b" ");
    w.put(reason_phrase(status).as_bytes());
    w.put(b"\r\n");
    for (name, value) in header_pairs(headers) {
        w.put(name.as_bytes());
        w.put(b": ");
        w.put(value.as_bytes());
        w.put(b"\r\n");
    }
    if auto_length(status, &flags) {
        w.put(b"content-length: ");
        w.put_uint(body.len() as u64);
        w.put(b"\r\n");
    }
    if !flags.connection {
        w.put(connection_line(keep_alive));
    }
    w.put(b"\r\n");
    if !head_only {
        w.put(body);
    }
    w.len()
}

fn uint_len(mut n: u64) -> usize {
    let mut len = 1;
    while n >= 10 {
        n /= 10;
        len += 1;
    }
    len
}

struct Wire<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> Wire<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn put(&mut self, bytes: &[u8]) {
        let end = (self.pos + bytes.len()).min(self.buf.len());
        let n = end - self.pos;
        self.buf[self.pos..end].copy_from_slice(&bytes[..n]);
        self.pos = end;
    }

    fn put_uint(&mut self, mut n: u64) {
        let mut tmp = [0u8; 20];
        let mut i = tmp.len();
        if n == 0 {
            self.put(b"0");
            return;
        }
        while n > 0 {
            i -= 1;
            tmp[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        self.put(&tmp[i..]);
    }

    fn len(&self) -> usize {
        self.pos
    }
}
