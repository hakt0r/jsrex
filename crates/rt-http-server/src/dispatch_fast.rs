use super::types::{BodySource, StagedRequest};
use super::Server;

const REC: usize = 48;
const HEADER: usize = 8;

const FLAG_KEEP: u32 = 1;
const FLAG_H2: u32 = 2;
const FLAG_NATIVE: u32 = 4;
const FLAG_BODY_REF: u32 = 8;

impl Server {
    /// Drain the requests staged since the last dispatch into `out`, packed as
    /// one blob. Returns the bytes written, or `Err(required)` when `out` is too
    /// small (nothing is dispatched in that case; the caller grows and retries).
    ///
    /// Layout (little-endian), the shape `js/rt/http/dispatch.js` reads:
    /// ```text
    /// u32 count, u32 connections
    /// count × 48-byte records:
    ///   u32 conn, u32 flags
    ///   u32 head_arena, u32 head_off, u32 head_len     // raw head, in place
    ///   u32 body_arena, u32 body_off, u32 body_len     // zero-copy body
    ///   u32 pool_body_off, u32 pool_body_len           // stitched body
    ///   u32 body_stream, u32 meta_off                  // meta: url/method/headers/trailers
    /// pool: stitched bodies and, for HTTP/2, the four metadata strings
    /// ```
    /// The HTTP/1.1 fast path references the request head in the receive arena;
    /// JS parses it lazily and no per-request serde object exists. HTTP/2 has no
    /// raw head, so its metadata is packed as four length-prefixed strings.
    pub fn dispatch_fast_into(&mut self, out: &mut [u8]) -> Result<usize, usize> {
        let start = self.dispatched.min(self.pending.len());
        let count = self.pending.len() - start;
        let pool_start = HEADER + count * REC;
        let pool_len: usize = self.pending[start..].iter().map(pool_len_of).sum();
        let required = pool_start + pool_len;
        if out.len() < required {
            return Err(required);
        }
        self.recycle_retired_heads();
        let staged = &self.pending[start..];
        put(out, 0, count as u32);
        put(out, 4, self.count);
        let mut pool_at = pool_start;

        for (i, req) in staged.iter().enumerate() {
            let mut flags = 0u32;
            if req.keep_alive {
                flags |= FLAG_KEEP;
            }
            if req.h2 {
                flags |= FLAG_H2;
            }
            let (head_arena, head_off, head_len) = match &req.raw_head {
                Some(head) => (head.arena, head.offset, head.len),
                None => {
                    flags |= FLAG_NATIVE;
                    (0, 0, 0)
                }
            };
            let (body_arena, body_off, body_len, pool_body_off, pool_body_len) = match &req.body {
                BodySource::Ref(body) => {
                    flags |= FLAG_BODY_REF;
                    (body.arena, body.offset, body.len, 0, 0)
                }
                BodySource::Owned(bytes) => {
                    out[pool_at..pool_at + bytes.len()].copy_from_slice(bytes);
                    let off = pool_at as u32;
                    pool_at += bytes.len();
                    (0, 0, 0, off, bytes.len() as u32)
                }
                BodySource::Empty => (0, 0, 0, 0, 0),
            };
            let meta_off = if flags & FLAG_NATIVE != 0 {
                let off = pool_at;
                pool_at = write_meta(out, pool_at, req);
                off as u32
            } else {
                0
            };
            let record = HEADER + i * REC;
            put(out, record, req.conn as u32);
            put(out, record + 4, flags);
            put(out, record + 8, head_arena);
            put(out, record + 12, head_off);
            put(out, record + 16, head_len);
            put(out, record + 20, body_arena);
            put(out, record + 24, body_off);
            put(out, record + 28, body_len);
            put(out, record + 32, pool_body_off);
            put(out, record + 36, pool_body_len);
            put(out, record + 40, req.body_stream.unwrap_or(0));
            put(out, record + 44, meta_off);
        }
        self.dispatched = self.pending.len();
        self.retire_head_slots(start);
        Ok(required)
    }
}

fn pool_len_of(req: &StagedRequest) -> usize {
    let body = match &req.body {
        BodySource::Owned(bytes) => bytes.len(),
        _ => 0,
    };
    if req.raw_head.is_some() {
        return body;
    }
    body + 16 + meta_len(req)
}

fn meta_len(req: &StagedRequest) -> usize {
    req.url.len() + req.method.len() + pairs_len(&req.headers) + pairs_len(&req.trailers)
}

fn pairs_len(pairs: &[(String, String)]) -> usize {
    pairs
        .iter()
        .map(|(name, value)| name.len() + value.len() + 2)
        .sum()
}

fn write_meta(out: &mut [u8], at: usize, req: &StagedRequest) -> usize {
    let mut cursor = at;
    cursor = put_bytes(out, cursor, &(req.url.len() as u32).to_le_bytes());
    cursor = put_bytes(out, cursor, &(req.method.len() as u32).to_le_bytes());
    cursor = put_bytes(out, cursor, &(pairs_len(&req.headers) as u32).to_le_bytes());
    cursor = put_bytes(
        out,
        cursor,
        &(pairs_len(&req.trailers) as u32).to_le_bytes(),
    );
    cursor = put_bytes(out, cursor, req.url.as_bytes());
    cursor = put_bytes(out, cursor, req.method.as_bytes());
    cursor = write_pairs(out, cursor, &req.headers);
    write_pairs(out, cursor, &req.trailers)
}

fn write_pairs(out: &mut [u8], at: usize, pairs: &[(String, String)]) -> usize {
    let mut cursor = at;
    for (name, value) in pairs {
        cursor = put_bytes(out, cursor, name.as_bytes());
        out[cursor] = 0;
        cursor += 1;
        cursor = put_bytes(out, cursor, value.as_bytes());
        out[cursor] = 0;
        cursor += 1;
    }
    cursor
}

fn put_bytes(out: &mut [u8], at: usize, bytes: &[u8]) -> usize {
    out[at..at + bytes.len()].copy_from_slice(bytes);
    at + bytes.len()
}

fn put(out: &mut [u8], at: usize, value: u32) {
    out[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
