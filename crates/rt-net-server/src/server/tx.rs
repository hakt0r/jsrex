use std::io;
use std::sync::Arc;

use rt_ring::{FdRef, Op, OpId};

use rt_net_common::http::Response;
use rt_net_common::sse::ServerSentEvent;

use super::{ConnId, ConnState, Handler, InflightTx, Server, SseSub, TickReport, TxSlot};

impl<H: Handler> Server<H> {
    /// Serialize `resp` straight into `conn`'s transmit accumulator.
    pub(super) fn enqueue_response(
        &mut self,
        conn: &mut ConnState,
        resp: &Response,
        report: &mut TickReport,
    ) -> io::Result<bool> {
        if let Some(src) = resp.sse_source() {
            conn.sse = Some(SseSub {
                cell: src.cell(),
                last: None,
            });
        }
        let need = resp.encoded_len();
        if need > self.tx.slot_size() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "rt-net: response larger than one transmit slot (body streaming is a later stage)",
            ));
        }
        self.tx_ensure(conn, need)?;
        let (slot, start) = {
            let acc = conn.accum.as_ref().expect("tx_ensure set accum");
            (acc.slot, acc.len)
        };
        let cap = self.tx.slot_size();
        let written = {
            let off = self.tx.slot_offset(slot) + start;
            let slice = self.tx.slice_mut(off, cap - start);
            resp.write_to(slice)
        };
        conn.accum.as_mut().expect("accum").len += written;
        report.responses += 1;
        Ok(!resp.keep_alive())
    }

    /// Write an SSE frame straight into `conn`'s transmit accumulator.
    pub(super) fn enqueue_frame(
        &mut self,
        conn: &mut ConnState,
        ev: &ServerSentEvent,
    ) -> io::Result<()> {
        let need = ev.encoded_len();
        if need > self.tx.slot_size() {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "rt-net: SSE frame larger than one transmit slot",
            ));
        }
        self.tx_ensure(conn, need)?;
        let (slot, start) = {
            let acc = conn.accum.as_ref().expect("tx_ensure set accum");
            (acc.slot, acc.len)
        };
        let cap = self.tx.slot_size();
        let written = {
            let off = self.tx.slot_offset(slot) + start;
            let slice = self.tx.slice_mut(off, cap - start);
            ev.write_to(slice)
        };
        conn.accum.as_mut().expect("accum").len += written;
        Ok(())
    }

    /// Ensure `conn`'s accumulator has `need` free bytes, flushing it first if
    /// necessary.
    pub(super) fn tx_ensure(&mut self, conn: &mut ConnState, need: usize) -> io::Result<()> {
        if let Some(acc) = conn.accum.as_ref() {
            if acc.len + need <= self.tx.slot_size() {
                return Ok(());
            }
            if conn.inflight.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "rt-net: transmit backpressure (a send is already in flight)",
                ));
            }
            let acc = conn.accum.take().expect("checked");
            if acc.len > 0 {
                if let Err(error) = self.submit_tx(conn, acc.slot, acc.len) {
                    self.tx.free(acc.slot);
                    return Err(error);
                }
            } else {
                self.tx.free(acc.slot);
            }
        }
        if conn.accum.is_none() {
            let slot = self.tx.alloc().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "rt-net: transmit arena exhausted",
                )
            })?;
            conn.accum = Some(TxSlot { slot, len: 0 });
        }
        Ok(())
    }

    /// Submit `slot` (the first `len` bytes) as a send, marking it in flight.
    fn submit_tx(&mut self, conn: &mut ConnState, slot: u32, len: usize) -> io::Result<()> {
        let reactor = Arc::clone(&self.reactor);
        let buf = self.tx.buf_ref(slot, 0, len);
        let op = reactor.submit(Op::Send {
            fd: FdRef::raw(conn.fd),
            buf,
        })?;
        conn.inflight = Some(InflightTx {
            op,
            slot,
            total: len as u32,
            sent: 0,
        });
        self.send_index.insert(op, conn.id);
        Ok(())
    }

    /// Flush `conn`'s buffered bytes: drain the WebSocket queue into slots, then
    /// submit whatever partial slot remains if nothing is in flight.
    pub(super) fn flush_conn(&mut self, cid: ConnId) -> io::Result<()> {
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Ok(());
        };
        let mut result = self.pump_conn(&mut conn);
        if result.is_ok() && conn.inflight.is_none() {
            if let Some(acc) = conn.accum.take() {
                if acc.len == 0 {
                    self.tx.free(acc.slot);
                } else {
                    result = self.submit_tx(&mut conn, acc.slot, acc.len);
                    if result.is_err() {
                        self.tx.free(acc.slot);
                    }
                }
            }
        }
        self.conns.insert(cid, conn);
        result
    }

    /// Move buffered WebSocket frames into transmit slots until a send is in
    /// flight or the queue drains. Called when frames are queued (`enqueue_ws`),
    /// when a send completes ([`finish_send`](Self::finish_send)) and each tick
    /// ([`flush_conn`](Self::flush_conn)). A frame may span slots — the receiver
    /// reassembles from the byte stream.
    pub(super) fn pump_conn(&mut self, conn: &mut ConnState) -> io::Result<()> {
        while conn.inflight.is_none() && conn.ws_out_pos < conn.ws_out.len() {
            if conn.accum.is_none() {
                let Some(slot) = self.tx.alloc() else {
                    return Ok(());
                };
                conn.accum = Some(TxSlot { slot, len: 0 });
            }
            let cap = self.tx.slot_size();
            let (slot, len) = match conn.accum.as_ref() {
                Some(acc) => (acc.slot, acc.len),
                None => return Ok(()),
            };
            if len >= cap {
                if let Some(acc) = conn.accum.take() {
                    if let Err(error) = self.submit_tx(conn, acc.slot, acc.len) {
                        self.tx.free(acc.slot);
                        return Err(error);
                    }
                }
                continue;
            }
            let take = (cap - len).min(conn.ws_out.len() - conn.ws_out_pos);
            let off = self.tx.slot_offset(slot) + len;
            self.tx
                .slice_mut(off, take)
                .copy_from_slice(&conn.ws_out[conn.ws_out_pos..conn.ws_out_pos + take]);
            conn.ws_out_pos += take;
            if let Some(acc) = conn.accum.as_mut() {
                acc.len += take;
            }
        }
        if conn.ws_out_pos == conn.ws_out.len() {
            conn.ws_out.clear();
            conn.ws_out_pos = 0;
            if conn.ws_out.capacity() > super::ws::WS_OUT_KEEP {
                conn.ws_out.shrink_to(super::ws::WS_OUT_KEEP);
            }
        }
        Ok(())
    }

    pub(super) fn finish_send(
        &mut self,
        cid: ConnId,
        op: OpId,
        result: i32,
        report: &mut TickReport,
    ) -> io::Result<()> {
        self.send_index.remove(&op);
        let Some(mut conn) = self.conns.remove(&cid) else {
            return Ok(());
        };
        let outcome = self.finish_send_inner(&mut conn, op, result, report);
        let completed = matches!(outcome, Ok(true));
        let pumped = if completed {
            self.pump_conn(&mut conn)
        } else {
            Ok(())
        };
        self.conns.insert(cid, conn);
        outcome.map(|_| ())?;
        pumped
    }

    /// Apply one send completion to `conn`. Returns `true` when the send fully
    /// completed (its slot is freed), `false` when a short write was resubmitted
    /// or the connection is failing.
    fn finish_send_inner(
        &mut self,
        conn: &mut ConnState,
        op: OpId,
        result: i32,
        report: &mut TickReport,
    ) -> io::Result<bool> {
        let Some(inf) = conn.inflight.take() else {
            return Ok(false);
        };
        if inf.op != op {
            conn.inflight = Some(inf);
            return Ok(false);
        }
        if result <= 0 {
            self.tx.free(inf.slot);
            conn.close_after_flush = true;
            report.errors += 1;
            return Ok(false);
        }
        let sent = inf.sent + result as u32;
        if sent < inf.total {
            // Short write: resubmit the remainder from the same slot.
            let buf = self
                .tx
                .buf_ref(inf.slot, sent as usize, (inf.total - sent) as usize);
            let newop = match self.reactor.submit(Op::Send {
                fd: FdRef::raw(conn.fd),
                buf,
            }) {
                Ok(op) => op,
                Err(error) => {
                    self.tx.free(inf.slot);
                    conn.close_after_flush = true;
                    report.errors += 1;
                    return Err(error);
                }
            };
            conn.inflight = Some(InflightTx {
                op: newop,
                sent,
                ..inf
            });
            self.send_index.insert(newop, conn.id);
            return Ok(false);
        }
        self.tx.free(inf.slot);
        Ok(true)
    }
}
