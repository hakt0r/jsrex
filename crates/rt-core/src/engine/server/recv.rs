use super::request_stream::{feed_h1_body, stage_h1};
use super::*;
use std::sync::Arc;

use rt_ring::BufRef;

use super::NetServer;

impl NetServer {
    pub(crate) fn pump_reads(&mut self, cid: u64) {
        let recv_op = match self.cget(cid) {
            Some(c) => c.recv_op,
            None => return,
        };
        // Clone the Arc so the arena slice borrows `reactor`, not `self`.
        let reactor = Arc::clone(&self.reactor);
        let mut refs = std::mem::take(&mut self.refs_scratch);
        refs.clear();
        reactor.take_refs_into(recv_op, &mut refs);
        for r in refs.drain(..) {
            let stitched = self.cget(cid).map(|c| !c.inbuf.is_empty()).unwrap_or(false);
            if stitched {
                let bytes = {
                    let arena = reactor.arena(r.arena);
                    arena[r.offset as usize..(r.offset as usize + r.len as usize)].to_vec()
                };
                self.consume_stitched(cid, &bytes);
            } else {
                let arena = reactor.arena(r.arena);
                let bytes = &arena[r.offset as usize..(r.offset as usize + r.len as usize)];
                self.consume_slot(cid, r, bytes);
            }
            self.held_recv.push(r);
        }
        self.refs_scratch = refs;
        self.pause_reads_if_full(cid);
    }

    /// Parse requests straight out of one receive slot (zero-copy).
    pub(crate) fn consume_slot(&mut self, cid: u64, r: BufRef, bytes: &[u8]) {
        let Some(mut conn) = self.ctake(cid) else {
            return;
        };
        if conn.ws.is_some() {
            self.feed_ws(&mut conn, bytes);
            self.cput(cid, conn);
            return;
        }
        let mut cursor = bytes;
        loop {
            if conn.req_body.is_some() {
                match feed_h1_body(self, &mut conn, cursor) {
                    Ok((used, done)) => {
                        cursor = &cursor[used..];
                        if !done {
                            break;
                        }
                    }
                    Err(_) => {
                        self.reject(&mut conn);
                        break;
                    }
                }
            }
            if cursor.is_empty() {
                break;
            }
            match rt_net::parse_request(cursor) {
                Ok(Some((req, used))) => {
                    let keep = conn.keep_alive && req.keep_alive();
                    let head_off = cursor.as_ptr() as usize - bytes.as_ptr() as usize;
                    let body = match req.body_ref() {
                        Some(body) if body.is_empty() => BodyRef::Empty,
                        Some(body) => BodyRef::Ref(BufRef {
                            arena: r.arena,
                            offset: r.offset
                                + (body.as_ptr() as usize - bytes.as_ptr() as usize) as u32,
                            len: body.len() as u32,
                        }),
                        None if req.body().is_empty() => BodyRef::Empty,
                        None => BodyRef::Owned(req.body().to_vec()),
                    };
                    self.pending.push(PendingRequest {
                        conn: cid,
                        keep_alive: keep,
                        head: HeadRef::Arena {
                            arena: r.arena,
                            off: r.offset + head_off as u32,
                            len: req.head_len() as u32,
                        },
                        body,
                        body_stream: None,
                    });
                    cursor = &cursor[used..];
                    if !keep {
                        conn.close_after_flush = true;
                        break;
                    }
                }
                Ok(None) => match rt_net::parse_request_head(cursor) {
                    Ok(Some(head)) if has_stream_body(&head) => {
                        let raw = &cursor[..head.head_len];
                        stage_h1(self, &mut conn, head, raw);
                        let body = &cursor[raw.len()..];
                        match feed_h1_body(self, &mut conn, body) {
                            Ok((used, done)) => {
                                cursor = &body[used..];
                                if !done {
                                    break;
                                }
                            }
                            Err(_) => {
                                self.reject(&mut conn);
                                break;
                            }
                        }
                    }
                    Ok(_) => {
                        conn.inbuf.extend_from_slice(cursor);
                        break;
                    }
                    Err(_) => {
                        self.reject(&mut conn);
                        break;
                    }
                },
                Err(_) => {
                    self.reject(&mut conn);
                    break;
                }
            }
        }
        self.cput(cid, conn);
    }

    /// Parse requests from the stitch buffer (a request spanned receive slots).
    pub(crate) fn consume_stitched(&mut self, cid: u64, bytes: &[u8]) {
        let Some(mut conn) = self.ctake(cid) else {
            return;
        };
        if conn.ws.is_some() {
            self.feed_ws(&mut conn, bytes);
            self.cput(cid, conn);
            return;
        }
        conn.inbuf.extend_from_slice(bytes);
        loop {
            if conn.req_body.is_some() {
                let inbuf = std::mem::take(&mut conn.inbuf);
                match feed_h1_body(self, &mut conn, &inbuf) {
                    Ok((used, done)) => {
                        conn.inbuf = inbuf[used..].to_vec();
                        if !done {
                            break;
                        }
                    }
                    Err(_) => {
                        conn.inbuf.clear();
                        self.reject(&mut conn);
                        break;
                    }
                }
            }
            if conn.inbuf.is_empty() {
                break;
            }
            match rt_net::parse_request(&conn.inbuf) {
                Ok(Some((req, used))) => {
                    let keep = conn.keep_alive && req.keep_alive();
                    let head = HeadRef::Owned(conn.inbuf[..req.head_len()].to_vec());
                    let body = if req.body().is_empty() {
                        BodyRef::Empty
                    } else {
                        BodyRef::Owned(req.body().to_vec())
                    };
                    conn.inbuf.drain(..used);
                    self.pending.push(PendingRequest {
                        conn: cid,
                        keep_alive: keep,
                        head,
                        body,
                        body_stream: None,
                    });
                    if !keep {
                        conn.close_after_flush = true;
                        break;
                    }
                }
                Ok(None) => match rt_net::parse_request_head(&conn.inbuf) {
                    Ok(Some(head)) if has_stream_body(&head) => {
                        let raw = conn.inbuf[..head.head_len].to_vec();
                        stage_h1(self, &mut conn, head, &raw);
                        conn.inbuf.drain(..raw.len());
                        let inbuf = std::mem::take(&mut conn.inbuf);
                        match feed_h1_body(self, &mut conn, &inbuf) {
                            Ok((used, done)) => {
                                conn.inbuf = inbuf[used..].to_vec();
                                if !done {
                                    break;
                                }
                            }
                            Err(_) => {
                                conn.inbuf.clear();
                                self.reject(&mut conn);
                                break;
                            }
                        }
                    }
                    Ok(_) => break,
                    Err(_) => {
                        conn.inbuf.clear();
                        self.reject(&mut conn);
                        break;
                    }
                },
                Err(_) => {
                    conn.inbuf.clear();
                    self.reject(&mut conn);
                    break;
                }
            }
        }
        self.cput(cid, conn);
    }

    fn reject(&mut self, conn: &mut ConnState) {
        let mut resp = rt_net::Response::bad_request();
        resp.header("x-parse-error", "malformed request");
        let bytes = resp.to_vec();
        let _ = self.push_parts(conn, &[&bytes]);
        self.dirty.push(conn.id);
        conn.close_after_flush = true;
    }
}

fn has_stream_body(head: &rt_net::RequestHead) -> bool {
    head.chunked || head.content_length.unwrap_or(0) > 0
}
