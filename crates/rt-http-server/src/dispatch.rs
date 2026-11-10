use std::path::PathBuf;

use super::respond_descriptor::as_descriptor;
use super::types::{DrainedRequests, ResponseDescriptor, StagedRequest};
use super::{ConnId, Server, TickReport};

pub(crate) use super::stream_ops::stream_on_conn;

pub(crate) struct SimpleResponse<'a> {
    pub(crate) status: u16,
    pub(crate) headers: &'a str,
    pub(crate) body: &'a [u8],
}

pub(crate) enum Slot<'a> {
    Deferred,
    Absent,
    Simple(SimpleResponse<'a>),
    Descriptor {
        descriptor: ResponseDescriptor,
        file: Option<PathBuf>,
    },
}

impl Server {
    /// The requests staged for JS since the last call, in arrival order.
    pub fn dispatch(&mut self) -> DrainedRequests {
        self.recycle_retired_heads();
        let start = self.dispatched.min(self.pending.len());
        let requests = self.pending[start..]
            .iter()
            .map(|r| StagedRequest {
                conn: r.conn,
                raw_head: r.raw_head,
                head_len: r.head_len,
                head_slot: r.head_slot,
                url: r.url.clone(),
                method: r.method.clone(),
                headers: r.headers.clone(),
                is_head: r.is_head,
                trailers: r.trailers.clone(),
                body: r.body.clone(),
                body_stream: r.body_stream,
                keep_alive: r.keep_alive,
                h2: r.h2,
                lease: None,
            })
            .collect();
        self.dispatched = self.pending.len();
        self.retire_head_slots(start);
        DrainedRequests {
            connections: self.count,
            requests,
        }
    }

    /// Return the head slots copied for the previous dispatch. JS copied those
    /// bytes synchronously while handling that dispatch.
    pub(crate) fn recycle_retired_heads(&mut self) {
        let slots = std::mem::take(&mut self.retired_heads);
        for slot in slots {
            self.plain.free(slot);
        }
    }

    /// Remember the head slots in `pending[start..]` for the next recycle pass.
    pub(crate) fn retire_head_slots(&mut self, start: usize) {
        let slots: Vec<u32> = self.pending[start.min(self.pending.len())..]
            .iter()
            .filter_map(|req| req.head_slot)
            .collect();
        self.retired_heads.extend(slots);
    }

    /// Apply the JS handler's response descriptors, in dispatch order, and queue
    /// the responses for encryption and send. A descriptor with status `0` is the
    /// "still pending" sentinel: its request stays queued in place, so a slow
    /// async handler does not hold back every later response. `None` means the
    /// handler took ownership of the request (upgrade/handoff) and consumes it.
    pub fn respond(&mut self, descriptors: Vec<Option<ResponseDescriptor>>) {
        self.respond_files(descriptors, Vec::new());
    }

    /// Like [`respond`](Self::respond), with an optional file body per
    /// descriptor. A large file on a kTLS HTTP/1.1 connection is sent with
    /// `sendfile` from the page cache; every other case reads it into the body.
    pub fn respond_files(
        &mut self,
        descriptors: Vec<Option<ResponseDescriptor>>,
        files: Vec<Option<std::path::PathBuf>>,
    ) {
        let count = descriptors.len();
        let mut files = files.into_iter();
        let slots = descriptors.into_iter().map(move |desc| {
            let file = files.next().flatten();
            match desc {
                None => Slot::Absent,
                Some(desc) if desc.is_deferred() => Slot::Deferred,
                Some(descriptor) => Slot::Descriptor { descriptor, file },
            }
        });
        self.apply_slots(count, slots);
    }

    pub(crate) fn apply_slots<'a>(
        &mut self,
        count: usize,
        slots: impl IntoIterator<Item = Slot<'a>>,
    ) {
        let mut pending = std::mem::take(&mut self.pending);
        let mut conns = std::mem::take(&mut self.pending_conns);
        let mut streams = std::mem::take(&mut self.pending_stream);
        let take = count.min(pending.len());
        let mut kept_pending = Vec::with_capacity(pending.len());
        let mut kept_conns = Vec::with_capacity(conns.len());
        let mut kept_streams = Vec::with_capacity(streams.len());
        let mut answered = 0usize;
        let mut touched: Vec<ConnId> = Vec::new();

        {
            let head = pending.drain(..take);
            let head_conns = conns.drain(..take);
            let head_streams = streams.drain(..take);
            for (((slot, req), cid), stream) in slots
                .into_iter()
                .zip(head)
                .zip(head_conns)
                .zip(head_streams)
            {
                let slot = if stream.is_some() {
                    as_descriptor(slot)
                } else {
                    slot
                };
                match slot {
                    Slot::Deferred => {
                        kept_pending.push(req);
                        kept_conns.push(cid);
                        kept_streams.push(stream);
                    }
                    Slot::Absent => {
                        self.finish_request_stream(req.body_stream);
                        self.release_buffered_body(cid);
                        answered += 1;
                    }
                    Slot::Simple(response) => {
                        self.finish_request_stream(req.body_stream);
                        self.release_buffered_body(cid);
                        answered += 1;
                        self.apply_simple(cid, &req, response, &mut touched);
                    }
                    Slot::Descriptor {
                        mut descriptor,
                        file,
                    } => {
                        self.finish_request_stream(req.body_stream);
                        self.release_buffered_body(cid);
                        answered += 1;
                        self.apply_descriptor(
                            cid,
                            &req,
                            stream,
                            &mut descriptor,
                            file,
                            &mut touched,
                        );
                    }
                }
            }
        }

        self.dispatched = self.dispatched.saturating_sub(answered);
        kept_pending.extend(pending);
        kept_conns.extend(conns);
        kept_streams.extend(streams);
        self.pending = kept_pending;
        self.pending_conns = kept_conns;
        self.pending_stream = kept_streams;

        for cid in touched {
            let _ = self.flush_conn(cid);
        }
        self.close_drained();
    }

    fn close_drained(&mut self) {
        let closable: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, c)| {
                c.close_after_flush
                    && c.sse.is_none()
                    && c.inflight.is_none()
                    && c.tx_len == 0
                    && c.pending_out() == 0
                    && c.file_send.is_none()
            })
            .map(|(id, _)| *id)
            .collect();
        let mut report = TickReport::default();
        for cid in closable {
            self.close_conn(cid, &mut report);
        }
    }
}
