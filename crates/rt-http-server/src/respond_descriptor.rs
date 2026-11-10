use std::path::PathBuf;

use rt_net::{Response, SseSource};

use super::dispatch::Slot;
use super::respond_wire::owned_headers;
use super::stream_ops::{bind_stream, forget_stream};
use super::tx::write_plaintext;
use super::types::{ResponseDescriptor, StagedRequest};
use super::{Conn, ConnId, FileSend, Server, SseSub};

/// Smallest file worth `sendfile`; below it a read is cheaper.
const FILE_SENDFILE_MIN: u64 = 16 * 1024;

pub(crate) fn as_descriptor(slot: Slot<'_>) -> Slot<'_> {
    match slot {
        Slot::Simple(simple) => Slot::Descriptor {
            descriptor: ResponseDescriptor {
                status: simple.status,
                headers: owned_headers(simple.headers),
                body: simple.body.to_vec(),
                sse: false,
                sse_cell: None,
            },
            file: None,
        },
        other => other,
    }
}

impl Server {
    pub(crate) fn apply_descriptor(
        &mut self,
        cid: ConnId,
        req: &StagedRequest,
        stream: Option<u32>,
        desc: &mut ResponseDescriptor,
        file: Option<PathBuf>,
        touched: &mut Vec<ConnId>,
    ) {
        if desc.sse {
            self.sse_active = true;
        }

        if !desc.sse {
            if let Some(id) = desc.sse_cell {
                let Some(mut conn) = self.conns.remove(&cid) else {
                    return;
                };
                self.start_stream(&mut conn, stream, id, req, desc);
                self.conns.insert(cid, conn);
                touched.push(cid);
                return;
            }
        }

        // HTTP/2: send directly through the stored `h2` connection. Borrow
        // the connection in place; no other server state is touched here.
        if let Some(stream) = stream {
            if let Some(path) = file.as_deref() {
                desc.body = std::fs::read(path).unwrap_or_default();
            }
            if let Some(conn) = self.conns.get_mut(&cid) {
                if desc.sse {
                    if let Some(cell) = desc.sse_cell {
                        conn.sse = Some(SseSub { cell, last: None });
                    }
                }
                if let Some(state) = conn.h2.as_mut() {
                    state.send_response(stream, desc);
                }
                let out = conn
                    .h2
                    .as_mut()
                    .map(|state| state.conn.take_out())
                    .unwrap_or_default();
                if !out.is_empty() {
                    let _ = write_plaintext(conn, &out);
                }
            }
            touched.push(cid);
            return;
        }

        let Some(mut conn) = self.conns.remove(&cid) else {
            return;
        };
        if file.is_some() || desc.body.len() >= super::ktls::KTLS_SWITCH_BYTES {
            conn.ktls_wanted = true;
        }
        let mut response = if desc.sse {
            if let Some(cell) = desc.sse_cell {
                conn.sse = Some(SseSub { cell, last: None });
                conn.close_after_flush = false;
                let mut r = Response::sse(SseSource::new(cell));
                r.set_status(desc.status);
                r
            } else {
                Response::new(desc.status)
            }
        } else {
            Response::new(desc.status)
        };
        for (name, value) in std::mem::take(&mut desc.headers) {
            response.header(name, value);
        }
        let keep = req.keep_alive && !conn.close_after_flush;
        if desc.sse {
            response.set_keep_alive(true);
        } else if let Some(path) = file.as_deref() {
            if self.start_file_response(&mut conn, desc, path, keep) {
                self.conns.insert(cid, conn);
                touched.push(cid);
                return;
            }
            response.set_body(std::fs::read(path).unwrap_or_default());
            response.set_keep_alive(keep);
            if !keep {
                conn.close_after_flush = true;
            }
        } else {
            response.set_body(std::mem::take(&mut desc.body));
            response.set_keep_alive(keep);
            if !keep {
                conn.close_after_flush = true;
            }
        }

        let written = self.enqueue_response(&mut conn, &response);
        if written.is_err() {
            conn.close_after_flush = true;
        }
        self.conns.insert(cid, conn);
        touched.push(cid);
    }

    fn start_stream(
        &mut self,
        conn: &mut Conn,
        h2: Option<u32>,
        id: u32,
        req: &StagedRequest,
        desc: &mut ResponseDescriptor,
    ) {
        if bodyless(req.is_head, desc.status) {
            forget_stream(id);
            self.send_empty(conn, h2, req, desc);
            return;
        }
        if let Some(stream) = h2 {
            match conn.h2.as_mut() {
                Some(state) => {
                    state
                        .conn
                        .send_stream_head(stream, desc.status, &desc.headers);
                    bind_stream(id, Some(conn.id), Some(stream), !req.keep_alive);
                }
                None => forget_stream(id),
            }
            return;
        }
        let keep = req.keep_alive && !conn.close_after_flush;
        if self
            .enqueue_stream_head(conn, desc.status, &desc.headers, keep)
            .is_err()
        {
            conn.close_after_flush = true;
            forget_stream(id);
            return;
        }
        bind_stream(id, Some(conn.id), None, !keep);
    }

    fn send_empty(
        &mut self,
        conn: &mut Conn,
        h2: Option<u32>,
        req: &StagedRequest,
        desc: &mut ResponseDescriptor,
    ) {
        if let Some(stream) = h2 {
            if let Some(state) = conn.h2.as_mut() {
                state
                    .conn
                    .send_response(stream, desc.status, &desc.headers, &[], false);
            }
            return;
        }
        let mut response = Response::new(desc.status);
        for (name, value) in std::mem::take(&mut desc.headers) {
            response.header(name, value);
        }
        let keep = req.keep_alive && !conn.close_after_flush;
        response.set_keep_alive(keep);
        if !keep {
            conn.close_after_flush = true;
        }
        if self.enqueue_response(conn, &response).is_err() {
            conn.close_after_flush = true;
        }
    }

    /// Stage a file response's header record and arm the `sendfile` body. Returns
    /// `false` when the connection is not eligible, in which case the caller
    /// reads the file instead.
    fn start_file_response(
        &mut self,
        conn: &mut Conn,
        desc: &ResponseDescriptor,
        path: &std::path::Path,
        keep_alive: bool,
    ) -> bool {
        if !conn.ktls || conn.inflight.is_some() || conn.pending_out() > 0 || conn.tx_len != 0 {
            return false;
        }
        let Ok(meta) = std::fs::metadata(path) else {
            return false;
        };
        let len = meta.len();
        if !meta.is_file() || len < FILE_SENDFILE_MIN {
            return false;
        }
        let Ok(file) = FileSend::from_path(path) else {
            return false;
        };
        let mut response = Response::new(desc.status);
        for (name, value) in &desc.headers {
            response.header(name.clone(), value.clone());
        }
        if !desc
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        {
            response.header("content-length", len.to_string());
        }
        response.set_keep_alive(keep_alive);
        let need = response.encoded_len();
        if need > self.tx.slot_size() {
            return false;
        }
        let written = response.write_to(&mut self.tx.slot_mut(conn.tx_slot)[..need]);
        conn.tx_len = written;
        conn.file_send = Some(file);
        conn.dirty = true;
        if !keep_alive {
            conn.close_after_flush = true;
        }
        true
    }
}

fn bodyless(is_head: bool, status: u16) -> bool {
    is_head || status < 200 || status == 204 || status == 304
}
