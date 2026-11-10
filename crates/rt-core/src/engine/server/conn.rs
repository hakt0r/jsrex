use super::listen::set_nodelay;
use super::*;
use std::io;
use std::os::fd::FromRawFd;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};

use rt_ring::{FdRef, Op, OpId, Reactor};

use super::NetServer;

/// Bound on drain passes spent waiting for a cancelled op to settle. Cancel is
/// a kernel-side operation; the target's terminal CQE follows without any
/// user-space progress.
const SETTLE_PASSES: usize = 4096;

/// Cancel `op` and reap its terminal completion, releasing the payload refs it
/// delivered. The fd or mapping it names may only be closed after this returns.
/// Returns whether the terminal completion was seen.
fn settle_op(reactor: &Reactor, op: OpId) -> bool {
    reactor.unwatch_op(op);
    let cancel = reactor.submit(Op::Cancel { target: op }).ok();
    let mut scratch = Vec::new();
    let mut settled = false;
    for _ in 0..SETTLE_PASSES {
        scratch.clear();
        reactor.drain(&mut scratch);
        settled = scratch.iter().any(|c| c.op == op);
        let missing = cancel.is_some_and(|cancel| {
            scratch
                .iter()
                .any(|c| c.op == cancel && c.result == -libc::ENOENT)
        });
        let rest: Vec<_> = scratch.drain(..).filter(|c| c.op != op).collect();
        reactor.defer(rest);
        if settled || missing {
            settled = true;
            break;
        }
        std::thread::yield_now();
    }
    for r in reactor.take_refs(op) {
        reactor.release(r);
    }
    reactor.unwatch_op(op);
    settled
}

impl NetServer {
    /// Settle `op` before the resource it names is closed or moved. Exposed for
    /// the teardown path in this module's siblings.
    pub(crate) fn settle_op(reactor: &Reactor, op: OpId) -> bool {
        settle_op(reactor, op)
    }

    #[inline]
    pub(crate) fn is_ws(&self, cid: u64) -> bool {
        self.cget(cid).is_some_and(|conn| conn.ws.is_some())
    }

    #[inline]
    pub(crate) fn cget(&self, cid: u64) -> Option<&ConnState> {
        self.conns.get(cid as usize).and_then(|c| c.as_ref())
    }

    #[inline]
    pub(crate) fn cget_mut(&mut self, cid: u64) -> Option<&mut ConnState> {
        self.conns.get_mut(cid as usize).and_then(|c| c.as_mut())
    }

    #[inline]
    pub(crate) fn ctake(&mut self, cid: u64) -> Option<ConnState> {
        self.conns.get_mut(cid as usize).and_then(|c| c.take())
    }

    #[inline]
    pub(crate) fn cput(&mut self, cid: u64, conn: ConnState) {
        let i = cid as usize;
        if i >= self.conns.len() {
            self.conns.resize_with(i + 1, || None);
        }
        self.conns[i] = Some(conn);
    }

    pub(crate) fn adopt(&mut self, fd: RawFd) {
        // SAFETY: the ring hands us an owned fd from `accept4`.
        self.adopt_owned(unsafe { OwnedFd::from_raw_fd(fd) });
    }

    /// Take ownership of a connected socket and serve it: arm the multishot
    /// `Recv` and register the connection. Used both for accepted fds and for
    /// fds adopted from a handoff channel.
    pub(crate) fn adopt_owned(&mut self, socket: OwnedFd) {
        set_nodelay(socket.as_raw_fd());
        let recv_op = match self.reactor.submit(Op::Recv {
            fd: FdRef::raw(socket.as_raw_fd()),
        }) {
            Ok(op) => op,
            // `socket` drops here, closing the fd.
            Err(_) => return,
        };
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
                socket,
                recv_op,
                inbuf: Vec::new(),
                segments: VecDeque::new(),
                open_tx: None,
                inflight: VecDeque::new(),
                keep_alive: true,
                read_closed: false,
                close_after_flush: false,
                touched: 0,
                sse: None,
                ws: None,
                req_body: None,
                read_paused: false,
            },
        );
        self.count += 1;
    }

    /// Detach a connection from the server **without closing it**: cancel its
    /// recv/send, drop its queued output, and return the owned socket so the
    /// caller can hand it to another runtime. Fails loudly for an unknown
    /// connection, or one with output mid-flight (whose tx slot the kernel may
    /// still be reading).
    pub(crate) fn detach_connection(&mut self, cid: u64) -> io::Result<OwnedFd> {
        self.drop_conn_requests(cid);
        let Some(conn) = self.ctake(cid) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "rt:net: no such connection to pass",
            ));
        };
        if !conn.inflight.is_empty()
            || !conn.segments.is_empty()
            || conn.open_tx.as_ref().map_or(false, |o| o.used > 0)
        {
            // Put it back and refuse: its bytes are still on the wire.
            self.cput(cid, conn);
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt:net: connection has pending output and cannot be passed",
            ));
        }
        if conn.ws.is_some() {
            self.cput(cid, conn);
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "rt:net: an upgraded WebSocket cannot be passed on the descriptor plane; use the state plane",
            ));
        }
        if conn.sse.is_some() {
            self.sse_subs = self.sse_subs.saturating_sub(1);
        }
        self.recv_index.remove(&conn.recv_op);
        settle_op(&self.reactor, conn.recv_op);
        self.pending.retain(|p| p.conn != cid);
        self.count = self.count.saturating_sub(1);
        self.free_ids.push(cid);
        let ConnState { socket, .. } = conn;
        Ok(socket)
    }

    pub(crate) fn close_conn(&mut self, cid: u64) {
        self.drop_conn_requests(cid);
        let Some(mut conn) = self.ctake(cid) else {
            return;
        };
        if conn.sse.is_some() {
            self.sse_subs = self.sse_subs.saturating_sub(1);
        }
        // Settle every in-flight send before its tx slot or external mapping is
        // reused: the kernel may still be reading both until the terminal CQE.
        for inf in std::mem::take(&mut conn.inflight) {
            self.send_index.remove(&inf.op);
            if settle_op(&self.reactor, inf.op) {
                self.release_inflight(inf);
            }
        }
        self.close_open_tx(&mut conn);
        while let Some(seg) = conn.segments.pop_front() {
            self.release_segment(seg);
        }
        self.recv_index.remove(&conn.recv_op);
        settle_op(&self.reactor, conn.recv_op);
        self.pending.retain(|p| p.conn != cid);
        self.count = self.count.saturating_sub(1);
        // Recycle the slot so long-running churn does not grow the slab.
        self.free_ids.push(cid);
        // `conn.socket` drops here, closing the fd.
    }

    pub(crate) fn on_eof(&mut self, cid: u64) {
        let (close_now, peer_closed) = {
            let Some(conn) = self.cget_mut(cid) else {
                return;
            };
            conn.read_closed = true;
            let peer_closed = match conn.ws.as_mut() {
                Some(ws) if !ws.close_sent => {
                    ws.close_sent = true;
                    true
                }
                _ => false,
            };
            let close_now = conn.segments.is_empty()
                && conn.inflight.is_empty()
                && conn.open_tx.as_ref().map_or(true, |o| o.used == 0);
            (close_now, peer_closed)
        };
        // A WebSocket whose peer vanished without a close frame (tab closed, process
        // killed) ends the JS `frames()` loop only if EOF is reported as a close.
        if peer_closed {
            self.ws_events.push((
                cid,
                Incoming::Close {
                    code: Some(1006),
                    reason: String::new(),
                },
            ));
        }
        if close_now {
            self.close_conn(cid);
        } else if let Some(conn) = self.cget_mut(cid) {
            conn.close_after_flush = true;
        }
    }

    /// Re-submit the multishot `Recv` for a connection whose op was terminated
    /// for lack of a provided buffer (`-ENOBUFS`). The data stays in the socket,
    /// so nothing is lost.
    pub(crate) fn rearm_recv(&mut self, cid: u64) -> io::Result<()> {
        let (fd, old) = match self.cget(cid) {
            Some(c) => (c.socket.as_raw_fd(), c.recv_op),
            None => return Ok(()),
        };
        let new_op = self.reactor.submit(Op::Recv { fd: FdRef::raw(fd) })?;
        self.recv_index.remove(&old);
        self.reactor.unwatch_op(old);
        self.recv_index.insert(new_op, cid);
        if let Some(conn) = self.cget_mut(cid) {
            conn.recv_op = new_op;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use rt_ring::Reactor;
    use rt_signals::Signals;

    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .expect("build tokio runtime")
    }

    fn server() -> (Arc<Reactor>, Signals, NetServer) {
        let reactor = Arc::new(Reactor::new(64).expect("reactor"));
        let mut signals = Signals::new();
        let server = NetServer::build(
            Arc::clone(&reactor),
            None,
            None,
            0,
            None,
            None,
            None,
            &mut signals,
        )
        .expect("server");
        (reactor, signals, server)
    }

    fn adopt_pair(server: &mut NetServer) -> UnixStream {
        let (ours, peer) = UnixStream::pair().expect("pair");
        ours.set_nonblocking(true).expect("nonblocking");
        server.adopt(ours.into_raw_fd());
        peer
    }

    /// A path no other test or repeated run can share.
    fn scratch_path(tag: &str) -> std::path::PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("jsrex-conn-{tag}-{}-{serial}", std::process::id()))
    }

    /// Whether `fd` still names the file at `path`. Checking the descriptor's
    /// target rather than `F_GETFD` is race-free: a sibling test thread may
    /// reuse a freed descriptor number for its own file, but not for this path.
    fn fd_names(path: &std::path::Path, fd: std::os::unix::io::RawFd) -> bool {
        std::fs::read_link(format!("/proc/self/fd/{fd}"))
            .is_ok_and(|target| target.file_name() == path.file_name())
    }

    fn wait_for_ref(reactor: &Reactor) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut out = Vec::new();
        while reactor.ready_refs() == 0 && Instant::now() < deadline {
            out.clear();
            reactor.drain(&mut out);
            if reactor.ready_refs() == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn detach_settles_the_recv_and_releases_unclaimed_refs() {
        runtime().block_on(async {
            let (reactor, _signals, mut server) = server();
            let mut peer = adopt_pair(&mut server);
            peer.write_all(b"GET / HTTP/1.1\r\n\r\n").expect("write");
            wait_for_ref(&reactor);
            assert!(reactor.ready_refs() > 0, "the recv delivered a payload ref");

            let fd = server.detach_connection(1).expect("detach");
            assert_eq!(
                reactor.ready_refs(),
                0,
                "handoff released the unclaimed ref"
            );
            assert_eq!(
                reactor.in_flight(),
                0,
                "the recv op settled before the fd moved"
            );
            drop(fd);
        });
    }

    #[test]
    fn closing_a_connection_releases_a_queued_file_mapping() {
        runtime().block_on(async {
            let (reactor, _signals, mut server) = server();
            let _peer = adopt_pair(&mut server);
            let path = scratch_path("file");
            std::fs::write(&path, b"file body").expect("seed");

            let mut conn = server.ctake(1).expect("conn");
            let queued = server.queue_file_body(&mut conn, path.to_str().expect("utf8"));
            assert!(queued, "the file body was queued");
            let file_fd = match conn.segments.back() {
                Some(Segment::Ext {
                    cleanup: Some(cleanup),
                    ..
                }) => cleanup.fd,
                _ => panic!("expected a file segment with cleanup"),
            };
            server.cput(1, conn);

            server.close_conn(1);
            assert!(
                !fd_names(&path, file_fd),
                "the queued file mapping's descriptor was released"
            );
            let _ = std::fs::remove_file(&path);
            drop(reactor);
        });
    }

    #[test]
    fn adopt_refuses_to_hand_off_a_websocket_on_the_descriptor_plane() {
        runtime().block_on(async {
            let (_reactor, _signals, mut server) = server();
            let _peer = adopt_pair(&mut server);
            let conn = server.cget_mut(1).expect("conn");
            conn.ws = Some(WsSub::new());
            let error = server.detach_connection(1).expect_err("must refuse");
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        });
    }
}
