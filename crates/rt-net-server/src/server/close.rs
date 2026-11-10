use super::{ConnId, Handler, Server, TickReport};

impl<H: Handler> Server<H> {
    /// Retire a connection as one unit: cancel its ops and free the accumulator,
    /// recv slot, in-flight send slot, and fd only once each op's terminal CQE
    /// has been reaped (or the graveyard deadline expires).
    pub(super) fn close_conn(&mut self, cid: ConnId, report: &mut TickReport) {
        let Some(conn) = self.conns.remove(&cid) else {
            return;
        };
        self.begin_retire(conn, report);
    }
}
