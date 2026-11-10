use super::*;
use rt_signals::Signals;

use super::NetServer;

impl NetServer {
    /// Emit an SSE frame to every subscribed connection whose source cell's
    /// `String` value moved since the last frame.
    pub(crate) fn flush_sse(&mut self, signals: &Signals) {
        if self.sse_subs == 0 {
            return;
        }
        let ids: Vec<u64> = self
            .conns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.as_ref().map_or(false, |c| c.sse.is_some()))
            .map(|(id, _)| id as u64)
            .collect();
        for cid in ids {
            let Some(mut conn) = self.ctake(cid) else {
                continue;
            };
            let frame = match conn.sse.as_mut() {
                Some(sub) => match signals.get::<String>(sub.cell) {
                    Some(payload) if sub.last.as_deref() != Some(payload.as_str()) => {
                        sub.last = Some(payload.clone());
                        Some(rt_net::ServerSentEvent::new(payload.clone()))
                    }
                    _ => None,
                },
                None => None,
            };
            if let Some(frame) = frame {
                let _ = self.enqueue_frame(&mut conn, &frame);
            }
            self.cput(cid, conn);
        }
    }

    /// Serialize an SSE frame into `conn`'s segment queue.
    pub(crate) fn enqueue_frame(
        &mut self,
        conn: &mut ConnState,
        frame: &rt_net::ServerSentEvent,
    ) -> io::Result<()> {
        let need = frame.encoded_len();
        if need > self.tx_slot {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "rt:net: SSE frame larger than one transmit slot",
            ));
        }
        let mut f = std::mem::take(&mut self.out_scratch);
        f.clear();
        f.resize(need, 0);
        let n = frame.write_to(&mut f);
        f.truncate(n);
        let result = self.push_parts(conn, &[&f]);
        self.out_scratch = f;
        if result.is_ok() {
            self.dirty.push(conn.id);
        }
        result
    }
}
