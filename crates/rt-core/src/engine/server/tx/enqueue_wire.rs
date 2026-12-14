use super::*;

impl NetServer {
    /// Serialize a full response (head + inline body) as one coalesced segment.
    pub(crate) fn enqueue_wire(
        &mut self,
        conn: &mut ConnState,
        status: u16,
        head: &[u8],
        body: &[u8],
        keep_alive: bool,
    ) {
        if self
            .queue_head(
                conn,
                status,
                head,
                Some(body.len() as u64),
                None,
                keep_alive,
                Some(body),
            )
            .is_err()
        {
            conn.close_after_flush = true;
            return;
        }
        self.dirty.push(conn.id);
    }
    /// Serialize a zero-copy response: head as a tx segment, body as an external
    /// (or file) segment. Both are queued and submitted in the same tick.
    pub(crate) fn enqueue_zerocopy(
        &mut self,
        conn: &mut ConnState,
        status: u16,
        head: &[u8],
        content_length: Option<u64>,
        content_type: Option<&str>,
        keep_alive: bool,
        body: BodyPlan,
    ) {
        if self
            .queue_head(
                conn,
                status,
                head,
                content_length,
                content_type,
                keep_alive,
                None,
            )
            .is_err()
        {
            if let BodyPlan::Ext { arena, .. } = &body {
                self.release_ext(*arena, None);
            }
            conn.close_after_flush = true;
            return;
        }
        match body {
            BodyPlan::Ext { arena, offset, len } => {
                self.queue_ext_body(conn, arena, offset, len);
            }
            BodyPlan::File { path } => {
                if !self.queue_file_body(conn, &path) {
                    conn.close_after_flush = true;
                    return;
                }
            }
            BodyPlan::None => {}
        }
        self.dirty.push(conn.id);
    }
}
