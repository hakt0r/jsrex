use std::io;

use rt_net_common::sse::ServerSentEvent;

use super::{ConnId, Handler, Server, TickReport};

impl<H: Handler> Server<H> {
    pub(super) fn flush_sse(
        &mut self,
        signals: &rt_signals::Signals,
        report: &mut TickReport,
    ) -> io::Result<()> {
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
        for (cid, payload) in changed {
            let Some(mut conn) = self.conns.remove(&cid) else {
                continue;
            };
            let result = self.enqueue_frame(&mut conn, &ServerSentEvent::new(payload));
            self.conns.insert(cid, conn);
            result?;
            report.events += 1;
        }
        Ok(())
    }
}
