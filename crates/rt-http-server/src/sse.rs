use rt_net::ServerSentEvent;
use rt_signals::Signals;

use super::{ConnId, Server, TickReport};

impl Server {
    pub(crate) fn flush_sse(&mut self, signals: &Signals, report: &mut TickReport) {
        if !self.sse_active {
            return;
        }
        let mut changed: Vec<(ConnId, String)> = Vec::new();
        for (cid, conn) in self.conns.iter_mut() {
            let Some(sub) = conn.sse.as_mut() else {
                continue;
            };
            let Some(payload) = signals.get::<String>(sub.cell) else {
                continue;
            };
            if sub.last.as_deref() != Some(payload.as_str()) {
                changed.push((*cid, payload.clone()));
                sub.last = Some(payload.clone());
            }
        }
        let mut failed = Vec::new();
        for (cid, payload) in changed {
            let Some(mut conn) = self.conns.remove(&cid) else {
                continue;
            };
            let event = ServerSentEvent::new(payload);
            let result = match conn.h2.as_mut() {
                Some(state) => {
                    state.send_frame_all(&event);
                    Ok(())
                }
                None => self.enqueue_frame(&mut conn, &event),
            };
            self.conns.insert(cid, conn);
            if result.is_err() {
                failed.push(cid);
                continue;
            }
            report.events += 1;
        }
        for cid in failed {
            self.fail_conn(cid, report);
        }
    }
}
