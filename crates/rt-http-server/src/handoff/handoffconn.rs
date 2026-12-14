use super::*;

impl HandoffConn {
    pub(crate) fn from_conn(conn: Conn) -> Self {
        // SAFETY: `conn` owned `fd` and is being consumed; ownership moves into
        // the `OwnedFd`, whose drop closes it if the handoff is refused.
        let fd = unsafe { OwnedFd::from_raw_fd(conn.fd) };
        Self {
            fd,
            peer: conn.peer,
            tls: conn.tls,
            ktls: conn.ktls,
            alpn: conn.alpn,
            ws: conn.ws,
            inbuf: conn.inbuf,
            out: conn.out,
            preface: conn.preface,
            read_closed: conn.read_closed,
            requests: conn.requests,
        }
    }

    pub(crate) fn into_conn(self, id: ConnId, recv_op: OpId, rx_slot: u32, tx_slot: u32) -> Conn {
        let Self {
            fd,
            peer,
            tls,
            ktls,
            alpn,
            ws,
            inbuf,
            out,
            preface,
            read_closed,
            requests,
        } = self;
        Conn {
            id,
            fd: fd.into_raw_fd(),
            peer,
            tls,
            ktls_ready: false,
            ktls_wanted: false,
            ktls_arming: false,
            ktls,
            recv_armed: true,
            rx_mode: super::super::RxMode::Multishot,
            rx_want: super::super::RxMode::Multishot,
            rx_switching: false,
            rx_armed_one_shot: false,
            ktls_rx_slot: None,
            ktls_rx_len: 0,
            plain_drained: true,
            recv_op,
            cipher: VecDeque::new(),
            cipher_off: 0,
            rx_slot,
            tx_slot,
            tx_len: 0,
            inflight: None,
            inbuf,
            head_pinned: false,
            needs_pump: false,
            dirty: false,
            queued: false,
            send_stall: None,
            read_closed,
            close_after_flush: false,
            requests,
            sse: None,
            ws,
            alpn,
            h2: None,
            out,
            out_off: 0,
            preface,
            req_body: None,
            tunnel: None,
            file_send: None,
        }
    }
}
