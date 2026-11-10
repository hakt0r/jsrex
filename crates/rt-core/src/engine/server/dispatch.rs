use super::super::wire::header_blob;
use super::*;

use super::super::ops::net::ResponseDescriptor;
use super::super::wire::{file_info, le_u32, put_u32};
use super::NetServer;

impl NetServer {
    /// Drain the staged requests into **one compact blob** for JS (see
    /// `js/rt/net.js` for the reader).
    ///
    /// Layout (little-endian):
    /// ```text
    /// u32 count
    /// u32 reserved
    /// count × 48-byte records:
    ///   u32 conn, u32 flags(bit0 keep_alive)
    ///   u32 meta_arena, u32 meta_off, u32 meta_len   // raw head: arena ref, or
    ///                                                // arena = 0xFFFFFFFF ⇒ blob pool
    ///   u32 body_arena, u32 body_off, u32 body_len, u32 has_arena_body
    ///   u32 pool_body_off, u32 pool_body_len, u32 reserved
    /// pool: only stitched (owned) heads/bodies
    /// ```
    /// The common path references the request head in place in the receive arena —
    /// no copy; JS parses it lazily (CONTRACTS §7). Bodies stay zero-copy (arena
    /// refs); only stitched bodies are copied into the pool.
    pub(crate) fn drain_fast(&mut self) -> (u32, Vec<u8>) {
        const REC: usize = 48;
        const META_POOL: u32 = 0xFFFF_FFFF;
        let pending = std::mem::take(&mut self.pending);
        let count = pending.len();
        let rec_start = 8usize;
        let pool_start = rec_start + count * REC;
        let pool_len: usize = pending
            .iter()
            .map(|p| {
                let h = match &p.head {
                    HeadRef::Owned(v) => v.len(),
                    _ => 0,
                };
                let b = match &p.body {
                    BodyRef::Owned(v) => v.len(),
                    _ => 0,
                };
                h + b
            })
            .sum();
        let mut blob = Vec::with_capacity(pool_start + pool_len);
        blob.extend_from_slice(&(count as u32).to_le_bytes());
        blob.extend_from_slice(&0u32.to_le_bytes());
        blob.resize(pool_start, 0);
        let mut pool: Vec<u8> = Vec::with_capacity(pool_len);
        for (i, p) in pending.iter().enumerate() {
            let (meta_arena, meta_off, meta_len) = match &p.head {
                HeadRef::Arena { arena, off, len } => (*arena, *off, *len),
                HeadRef::Owned(v) => {
                    let o = (pool_start + pool.len()) as u32;
                    pool.extend_from_slice(v);
                    (META_POOL, o, v.len() as u32)
                }
            };
            let (body_arena, body_off, body_len, has_arena, pool_body_off, pool_body_len) =
                match &p.body {
                    BodyRef::Ref(r) => (r.arena, r.offset, r.len, 1u32, 0u32, 0u32),
                    BodyRef::Owned(v) => {
                        let o = (pool_start + pool.len()) as u32;
                        pool.extend_from_slice(v);
                        (0u32, 0u32, 0u32, 0u32, o, v.len() as u32)
                    }
                    BodyRef::Empty => (0u32, 0u32, 0u32, 0u32, 0u32, 0u32),
                };
            let rec = rec_start + i * REC;
            put_u32(&mut blob, rec, p.conn as u32);
            put_u32(&mut blob, rec + 4, p.keep_alive as u32);
            put_u32(&mut blob, rec + 8, meta_arena);
            put_u32(&mut blob, rec + 12, meta_off);
            put_u32(&mut blob, rec + 16, meta_len);
            put_u32(&mut blob, rec + 20, body_arena);
            put_u32(&mut blob, rec + 24, body_off);
            put_u32(&mut blob, rec + 28, body_len);
            put_u32(&mut blob, rec + 32, has_arena);
            put_u32(&mut blob, rec + 36, pool_body_off);
            put_u32(&mut blob, rec + 40, pool_body_len);
            put_u32(&mut blob, rec + 44, p.body_stream.unwrap_or(0));
        }
        blob.extend_from_slice(&pool);
        (self.count, blob)
    }

    /// Apply the JS glue's compact response batch (see `net.js` for the writer).
    ///
    /// Layout: `u32 count`, then `count` × 32-byte records
    /// `{conn, status, flags(bit0 keep_alive), sse_cell, head_off, head_len,
    /// body_off, body_len}`, then the pool. Each response is serialized **straight
    /// into the transmit arena** — no `Response`/`Headers`/`String` allocation.
    pub(crate) fn submit_fast(&mut self, blob: &[u8]) {
        if blob.len() < 4 {
            return;
        }
        // Record layout (48 bytes):
        //   conn, status, flags(bit0 keep), sse
        //   head_off, head_len
        //   body_off, body_len          (inline body pool range, or file path)
        //   body_kind                   0 inline, 1 external arena, 2 file
        //   body_arena, body_ext_off, body_ext_len
        const REC: usize = 48;
        let count = le_u32(blob, 0) as usize;
        let mut p = 4usize;
        for _ in 0..count {
            if p + REC > blob.len() {
                break;
            }
            let conn_id = le_u32(blob, p) as u64;
            let status = le_u32(blob, p + 4) as u16;
            let flags = le_u32(blob, p + 8);
            let request_stream = flags >> 1;
            let head_off = le_u32(blob, p + 16) as usize;
            let head_len = le_u32(blob, p + 20) as usize;
            let body_off = le_u32(blob, p + 24) as usize;
            let body_len = le_u32(blob, p + 28) as usize;
            let kind = le_u32(blob, p + 32);
            let body_arena = le_u32(blob, p + 36);
            let body_ext_off = le_u32(blob, p + 40);
            let body_ext_len = le_u32(blob, p + 44);
            p += REC;
            let head = blob
                .get(head_off..head_off.saturating_add(head_len))
                .unwrap_or(&[]);
            let req_keep = flags & 1 != 0;
            self.finish_request_stream((request_stream != 0).then_some(request_stream));
            let Some(mut conn) = self.ctake(conn_id) else {
                if kind == 1 {
                    self.release_ext(body_arena, None);
                }
                continue;
            };
            let keep = conn.keep_alive && !conn.close_after_flush && req_keep;
            if !keep {
                conn.close_after_flush = true;
            }
            match kind {
                1 => {
                    self.enqueue_zerocopy(
                        &mut conn,
                        status,
                        head,
                        Some(body_ext_len as u64),
                        None,
                        keep,
                        BodyPlan::Ext {
                            arena: body_arena,
                            offset: body_ext_off,
                            len: body_ext_len,
                        },
                    );
                }
                2 => {
                    let path = std::str::from_utf8(
                        blob.get(body_off..body_off.saturating_add(body_len))
                            .unwrap_or(&[]),
                    )
                    .unwrap_or("")
                    .to_string();
                    if path.is_empty() {
                        conn.close_after_flush = true;
                    } else {
                        let (size, ct) = file_info(&path);
                        self.enqueue_zerocopy(
                            &mut conn,
                            status,
                            head,
                            Some(size),
                            ct,
                            keep,
                            BodyPlan::File { path },
                        );
                    }
                }
                _ => {
                    let body = blob
                        .get(body_off..body_off.saturating_add(body_len))
                        .unwrap_or(&[]);
                    self.enqueue_wire(&mut conn, status, head, body, keep);
                }
            }
            self.cput(conn_id, conn);
        }
        let dirty: Vec<u64> = std::mem::take(&mut self.dirty);
        for cid in dirty {
            self.flush_conn(cid);
        }
    }

    /// Apply the JS handler's response descriptors, in the order the requests
    /// were dispatched (the SSE + zero-copy fallback path).
    pub(crate) fn respond(&mut self, descriptors: Vec<ResponseDescriptor>) {
        for desc in descriptors {
            let Some(conn_id) = desc.conn.map(u64::from) else {
                continue;
            };
            self.finish_request_stream(desc.request_stream);
            let Some(mut conn) = self.ctake(conn_id) else {
                if let Some(r) = desc.body_ref {
                    self.release_ext(r.arena, None);
                }
                continue;
            };
            let request_keep = desc.keep.unwrap_or(true);

            // Header block: SSE preamble + the JS headers. `queue_head` adds the
            // status line, `content-length`, `content-type` (for files) and
            // `connection` as needed.
            let mut headers: Vec<u8> = Vec::new();
            if desc.sse {
                headers.extend_from_slice(b"content-type: text/event-stream\r\n");
                headers.extend_from_slice(b"cache-control: no-cache\r\n");
            }
            for (name, value) in header_blob(&desc.headers) {
                headers.extend_from_slice(name.as_bytes());
                headers.extend_from_slice(b": ");
                headers.extend_from_slice(value.as_bytes());
                headers.extend_from_slice(b"\r\n");
            }

            if desc.sse {
                if let Some(cell) = desc.sse_cell {
                    if conn.sse.is_none() {
                        self.sse_subs += 1;
                    }
                    conn.sse = Some(SseSub { cell, last: None });
                }
                conn.keep_alive = true;
                conn.close_after_flush = false;
                self.enqueue_zerocopy(
                    &mut conn,
                    desc.status,
                    &headers,
                    None,
                    None,
                    true,
                    BodyPlan::None,
                );
            } else if desc.stream.is_some() {
                conn.keep_alive = true;
                conn.close_after_flush = false;
                self.enqueue_zerocopy(
                    &mut conn,
                    desc.status,
                    &headers,
                    None,
                    None,
                    true,
                    BodyPlan::None,
                );
            } else {
                let keep = conn.keep_alive && !conn.close_after_flush && request_keep;
                if !keep {
                    conn.close_after_flush = true;
                }
                if let Some(path) = desc.body_file {
                    let (size, ct) = file_info(&path);
                    self.enqueue_zerocopy(
                        &mut conn,
                        desc.status,
                        &headers,
                        Some(size),
                        ct,
                        keep,
                        BodyPlan::File { path },
                    );
                } else if let Some(r) = desc.body_ref {
                    self.enqueue_zerocopy(
                        &mut conn,
                        desc.status,
                        &headers,
                        Some(r.len as u64),
                        None,
                        keep,
                        BodyPlan::Ext {
                            arena: r.arena,
                            offset: r.offset,
                            len: r.len,
                        },
                    );
                } else {
                    let body = desc.body.map(|b| b.0).unwrap_or_default();
                    self.enqueue_wire(&mut conn, desc.status, &headers, &body, keep);
                }
            }
            self.cput(conn_id, conn);
        }
        let dirty: Vec<u64> = std::mem::take(&mut self.dirty);
        for cid in dirty {
            self.flush_conn(cid);
        }
    }
}
