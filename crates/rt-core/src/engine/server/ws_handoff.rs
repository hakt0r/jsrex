use std::collections::{HashMap, VecDeque};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Mutex, OnceLock};

use rt_ring::{FdRef, Op};

use super::listen::set_nodelay;
use super::{ConnState, NetServer, WsSub};

const HANDOFF_CAPACITY: usize = 64;

static REGISTRY: OnceLock<Mutex<HashMap<String, VecDeque<WsHandoff>>>> = OnceLock::new();

pub(super) struct WsHandoff {
    socket: OwnedFd,
    inbuf: Vec<u8>,
    ws: WsSub,
    keep_alive: bool,
    read_closed: bool,
    close_after_flush: bool,
}

impl NetServer {
    pub(crate) fn pass_connection_ws(&mut self, cid: u64, channel: &str) -> io::Result<()> {
        ensure_room(channel)?;
        let Some(conn) = self.ctake(cid) else {
            return Err(unknown_conn(cid));
        };
        if let Err(error) = check_ws_handoff(&conn) {
            self.cput(cid, conn);
            return Err(error);
        }
        self.recv_index.remove(&conn.recv_op);
        NetServer::settle_op(&self.reactor, conn.recv_op);
        self.pending.retain(|p| p.conn != cid);
        self.count = self.count.saturating_sub(1);
        self.free_ids.push(cid);
        let ConnState {
            socket,
            inbuf,
            keep_alive,
            read_closed,
            close_after_flush,
            ws,
            ..
        } = conn;
        let Some(ws) = ws else {
            return Err(not_ws());
        };
        pass(
            channel,
            WsHandoff {
                socket,
                inbuf,
                ws,
                keep_alive,
                read_closed,
                close_after_flush,
            },
        )
    }

    pub(super) fn adopt_ws(&mut self, state: WsHandoff) -> io::Result<()> {
        set_nodelay(state.socket.as_raw_fd());
        let recv_op = self.reactor.submit(Op::Recv {
            fd: FdRef::raw(state.socket.as_raw_fd()),
        })?;
        let id = self.free_ids.pop().unwrap_or_else(|| {
            let id = self.next_id;
            self.next_id += 1;
            id
        });
        self.recv_index.insert(recv_op, id);
        self.cput(
            id,
            ConnState {
                id,
                socket: state.socket,
                recv_op,
                inbuf: state.inbuf,
                segments: VecDeque::new(),
                open_tx: None,
                inflight: VecDeque::new(),
                keep_alive: state.keep_alive,
                read_closed: state.read_closed,
                close_after_flush: state.close_after_flush,
                touched: 0,
                sse: None,
                ws: Some(state.ws),
                req_body: None,
                read_paused: false,
            },
        );
        self.count += 1;
        self.adopted_ws.push(id);
        Ok(())
    }

    pub(crate) fn take_adopted_ws(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.adopted_ws)
    }

    /// Release every handoff parked on `channel` (its adopting server is gone).
    pub(crate) fn discard_handoffs(channel: &str) {
        discard(channel);
    }

    pub(super) fn drain_ws_handoffs(&mut self, channel: &str) {
        while let Some(state) = take(channel) {
            if let Err(error) = self.adopt_ws(state) {
                eprintln!("rt:net: ws handoff adopt failed; connection dropped: {error}");
            }
        }
    }
}

fn pass(channel: &str, conn: WsHandoff) -> io::Result<()> {
    let mut map = registry().lock().map_err(|_| poisoned())?;
    let queue = map.entry(channel.to_owned()).or_default();
    if queue.len() >= HANDOFF_CAPACITY {
        return Err(channel_full(channel));
    }
    queue.push_back(conn);
    Ok(())
}

fn ensure_room(channel: &str) -> io::Result<()> {
    let mut map = registry().lock().map_err(|_| poisoned())?;
    let queue = map.entry(channel.to_owned()).or_default();
    if queue.len() >= HANDOFF_CAPACITY {
        return Err(channel_full(channel));
    }
    Ok(())
}

/// Drop every handoff queued on `channel`. Used when its adopting server goes
/// away: the waiting sockets (and any state they carry) are released here.
pub(crate) fn discard(channel: &str) {
    let Ok(mut map) = registry().lock() else {
        return;
    };
    map.remove(channel);
}

fn channel_full(channel: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt:net: ws handoff channel {channel:?} is full"),
    )
}

fn take(channel: &str) -> Option<WsHandoff> {
    let mut map = registry().lock().ok()?;
    let conn = map.get_mut(channel).and_then(|queue| queue.pop_front());
    if map.get(channel).is_some_and(|queue| queue.is_empty()) {
        map.remove(channel);
    }
    conn
}

fn registry() -> &'static Mutex<HashMap<String, VecDeque<WsHandoff>>> {
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn check_ws_handoff(conn: &ConnState) -> io::Result<()> {
    if conn.ws.is_none() {
        return Err(not_ws());
    }
    if !conn.inflight.is_empty()
        || !conn.segments.is_empty()
        || conn.open_tx.as_ref().map_or(false, |open| open.used > 0)
    {
        return Err(refuse(io::ErrorKind::WouldBlock, "output is in flight"));
    }
    if conn.sse.is_some() {
        return Err(refuse(
            io::ErrorKind::InvalidInput,
            "an SSE subscription is live",
        ));
    }
    Ok(())
}

fn not_ws() -> io::Error {
    refuse(
        io::ErrorKind::InvalidInput,
        "the connection is not an upgraded WebSocket",
    )
}

fn refuse(kind: io::ErrorKind, reason: &str) -> io::Error {
    io::Error::new(
        kind,
        format!("rt:net: connection cannot be handed off: {reason}"),
    )
}

fn unknown_conn(cid: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net: no connection {cid}"),
    )
}

fn poisoned() -> io::Error {
    io::Error::other("rt:net: ws handoff registry poisoned")
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::fd::{FromRawFd, IntoRawFd};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    use super::*;

    #[test]
    fn discarding_a_channel_drops_its_queued_handoffs() {
        let (ours, mut peer) = UnixStream::pair().expect("pair");
        let fd = ours.into_raw_fd();
        // SAFETY: `fd` is the only owner; `WsHandoff` takes it over.
        let socket = unsafe { OwnedFd::from_raw_fd(fd) };
        pass(
            "jsrex-test-discard",
            WsHandoff {
                socket,
                inbuf: Vec::new(),
                ws: WsSub::new(),
                keep_alive: true,
                read_closed: false,
                close_after_flush: false,
            },
        )
        .expect("queue");
        assert!(
            unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0,
            "queued fd is open"
        );

        discard("jsrex-test-discard");
        peer.set_read_timeout(Some(Duration::from_secs(1)))
            .expect("timeout");
        let mut buf = [0u8; 1];
        assert_eq!(
            peer.read(&mut buf).expect("read"),
            0,
            "teardown closed the queued socket"
        );
    }
}
