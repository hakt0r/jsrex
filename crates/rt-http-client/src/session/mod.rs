//! Persistent HTTP/2 client sessions.
//!
//! A session owns one established connection and the in-house [`H2Client`]
//! state machine. Sessions are keyed by `(scheme, host, port, alpn)` and parked
//! in a process-wide pool between requests, so a `fetch` loop reuses the same
//! TCP/TLS connection. Each session carries one request at a time; concurrency
//! comes from the number of pooled sessions, never from stream interleaving.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};

use rt_net::{FetchRequest, FetchedResponse, Headers, Url, Version};
use rt_ring::Reactor;

use rt_http_common::arena::{self, SlotArena};
use rt_http_common::http2::{H2Client, H2Head, H2Request, H2Response};
use rt_http_common::sys;

use super::retire;
use super::wire::{await_op, set_nodelay};

mod body;
mod link;

pub(crate) use body::{roundtrip, start_stream};
pub(crate) use link::Inflight;
use link::Link;

/// How long a driver sleeps on the ring when no completion is ready.
pub(crate) const IDLE_WAIT: Duration = Duration::from_millis(2);
/// Idle sessions parked per key; excess connections are closed, not hoarded.
const MAX_IDLE_PER_KEY: usize = 8;
/// Parked sessions for one reactor; unique proxy SNI names must not grow the
/// pool without bound.
const MAX_IDLE_TOTAL: usize = 64;
/// Close a parked connection that has been idle this long. Servers close idle
/// keep-alives on their own schedule; holding the fd longer only risks
/// CLOSE-WAIT sockets the pool cannot see.
const IDLE_TTL: Duration = Duration::from_secs(30);

/// The reuse identity of a connection.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct SessionKey {
    scheme: String,
    host: String,
    port: u16,
    alpn: &'static str,
}

impl SessionKey {
    pub(crate) fn new(scheme: &str, host: &str, port: u16, alpn: &'static str) -> Self {
        Self {
            scheme: scheme.to_string(),
            host: host.to_string(),
            port,
            alpn,
        }
    }
}

/// One live HTTP/2 connection plus its driver.
pub(crate) struct H2Session {
    key: SessionKey,
    reactor: Weak<Reactor>,
    link: Link,
    driver: H2Client,
    inflight: Option<Inflight>,
    parked_at: Option<Instant>,
}

impl H2Session {
    fn new(key: SessionKey, reactor: &Arc<Reactor>, link: Link) -> Self {
        Self {
            key,
            reactor: Arc::downgrade(reactor),
            link,
            driver: H2Client::new(),
            inflight: None,
            parked_at: None,
        }
    }

    pub(crate) fn submit(&mut self, request: H2Request, streaming: bool) -> io::Result<u32> {
        self.driver.submit(request, streaming)
    }

    /// One non-blocking drive pass: route completions, feed the driver, send its
    /// output, and fail the exchange if the transport died underneath it.
    pub(crate) fn pump(&mut self) -> io::Result<()> {
        self.link.drive(&mut self.driver, &mut self.inflight)?;
        if self.link.eof() && !self.driver.is_idle() {
            self.driver.fail_transport(eof());
        }
        Ok(())
    }

    pub(crate) fn take_result(&mut self) -> Option<io::Result<H2Response>> {
        self.driver.take_result()
    }

    pub(crate) fn take_head(&mut self) -> Option<H2Head> {
        self.driver.take_head()
    }

    pub(crate) fn take_chunks(&mut self) -> Vec<Vec<u8>> {
        self.driver.take_chunks()
    }

    pub(crate) fn body_done(&self) -> bool {
        self.driver.body_done()
    }

    pub(crate) fn release(&mut self) {
        self.driver.release_stream();
    }

    /// Whether the connection may serve another request right now.
    pub(crate) fn reusable(&self) -> bool {
        self.alive() && self.link.settled() && (self.inflight.is_none() || self.link.has_tx())
    }

    /// Whether the parked connection is still worth keeping: its reactor has an
    /// owner, its transport is open, and its driver is idle.
    fn alive(&self) -> bool {
        self.reactor.strong_count() > 0
            && !self.driver.is_closed()
            && !self.link.eof()
            && self.driver.is_idle()
            && self.link.fd() >= 0
    }

    pub(crate) fn close(&mut self) {
        let send = self.inflight.take().map(|inf| inf.op);
        self.link.close_with(send);
    }

    fn pause(&mut self) {
        self.link.arm();
        self.release_tx_if_idle();
        self.parked_at = Some(Instant::now());
    }

    /// Drop the transmit arena only when no send still references it; a pending
    /// send keeps the arena until the tick's sweep reaps its completion.
    fn release_tx_if_idle(&mut self) {
        if self.inflight.is_none() && self.link.settled() {
            self.link.park();
        }
    }

    fn resume(&mut self) -> io::Result<()> {
        let reactor = self.reactor.upgrade().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotConnected, "rt-http h2: reactor is gone")
        })?;
        self.link.resume(&reactor)?;
        self.link.arm();
        self.parked_at = None;
        Ok(())
    }

    pub(crate) async fn wait(&self) -> io::Result<()> {
        let reactor = self.reactor.upgrade().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotConnected, "rt-http h2: reactor is gone")
        })?;
        let mut ops = vec![self.link.recv_op()];
        if let Some(inf) = self.inflight.as_ref() {
            ops.push(inf.op);
        }
        reactor.wait_watched(&ops, IDLE_WAIT).await
    }
}

impl Drop for H2Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// Close every idle session parked for `reactor` (tests and engine teardown).
pub fn close_idle(reactor: &Arc<Reactor>) {
    let ptr = Arc::as_ptr(reactor) as usize;
    let mut guard = lock();
    let keys: Vec<(usize, SessionKey)> = guard
        .keys()
        .filter(|(owner, _)| *owner == ptr)
        .cloned()
        .collect();
    for key in keys {
        if let Some(mut sessions) = guard.remove(&key) {
            for mut session in sessions.drain(..) {
                session.close();
            }
        }
    }
}

/// Establish a prior-knowledge h2c session.
pub(crate) async fn connect_clear(
    reactor: &Arc<Reactor>,
    url: &Url,
    addr: std::net::SocketAddr,
    deadline: Instant,
) -> io::Result<H2Session> {
    arena::ensure_recv_arena(reactor)?;
    let tx = SlotArena::new(Arc::clone(reactor), arena::TX_SLOT, super::CLIENT_TX_COUNT)?;
    let fd = sys::tcp_socket(addr)?;
    set_nodelay(fd);
    let connect_op = reactor.submit(rt_ring::Op::Connect {
        fd: rt_ring::FdRef::raw(fd),
        addr: sys::tcp_sockaddr(addr),
    })?;
    match await_op(reactor, connect_op, deadline).await {
        Ok(c) if c.result == 0 => {}
        Ok(c) => {
            sys::close(fd);
            return Err(io::Error::from_raw_os_error(-c.result));
        }
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    }
    let recv_op = match reactor.submit(rt_ring::Op::Recv {
        fd: rt_ring::FdRef::raw(fd),
    }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    };
    let key = SessionKey::new("http", &url.host, url.port, "h2");
    let link = Link::clear(reactor, fd, recv_op, tx);
    Ok(H2Session::new(key, reactor, link))
}

/// Adopt a completed TLS handshake as an h2 session.
pub(crate) fn tls_session(
    reactor: &Arc<Reactor>,
    url: &Url,
    server_name: &str,
    client: super::tls_client::TlsClient,
) -> H2Session {
    let key = SessionKey::new("https", server_name, url.port, "h2");
    H2Session::new(key, reactor, Link::tls(client))
}

/// Remove an idle session for `key`, if one is parked.
pub(crate) fn take(reactor: &Arc<Reactor>, key: &SessionKey) -> Option<H2Session> {
    let pool_key = (Arc::as_ptr(reactor) as usize, key.clone());
    let mut guard = lock();
    prune_dead(&mut guard);
    let mut sessions = guard.remove(&pool_key)?;
    while let Some(mut session) = sessions.pop() {
        if session.resume().is_err() {
            continue;
        }
        let _ = session.pump();
        if session.reusable() {
            if !sessions.is_empty() {
                guard.insert(pool_key, sessions);
            }
            sweep(&mut guard, Instant::now());
            return Some(session);
        }
    }
    None
}

/// Park a reusable session for a later request.
pub(crate) fn put(mut session: H2Session) {
    let _ = session.pump();
    if !session.reusable() {
        return;
    }
    let Some(reactor) = session.reactor.upgrade() else {
        return;
    };
    let pool_key = (Arc::as_ptr(&reactor) as usize, session.key.clone());
    session.pause();
    drop(reactor);
    let mut guard = lock();
    prune_dead(&mut guard);
    let sessions = guard.entry(pool_key).or_default();
    if sessions.len() < MAX_IDLE_PER_KEY {
        sessions.push(session);
    }
    sweep(&mut guard, Instant::now());
}

/// Close parked sessions of `reactor` that are past `IDLE_TTL` or no longer
/// alive, and drop entries whose reactor is gone. Called once per engine tick so
/// an idle-but-live process releases them without any request traffic.
pub fn sweep_idle(reactor: &Arc<Reactor>) {
    retire::progress(reactor);
    let ptr = Arc::as_ptr(reactor) as usize;
    let now = Instant::now();
    let mut guard = lock();
    prune_dead(&mut guard);
    for ((owner, _), sessions) in guard.iter_mut() {
        if *owner == ptr {
            for session in sessions.iter_mut() {
                if session.link.has_tx() {
                    let _ = session.pump();
                    session.release_tx_if_idle();
                }
            }
            sessions.retain(|session| !expired(session, now) && session.alive());
        }
    }
    guard.retain(|_, sessions| !sessions.is_empty());
}

/// Close parked sessions that are dead, past their idle TTL, or above the
/// per-reactor bound. Oldest first.
fn sweep(guard: &mut HashMap<(usize, SessionKey), Vec<H2Session>>, now: Instant) {
    for sessions in guard.values_mut() {
        sessions.retain(|session| !expired(session, now) && session.alive());
    }
    guard.retain(|_, sessions| !sessions.is_empty());
    let mut total: usize = guard.values().map(Vec::len).sum();
    while total > MAX_IDLE_TOTAL {
        let oldest = guard
            .iter()
            .filter_map(|(key, sessions)| {
                sessions
                    .first()
                    .map(|session| (key.clone(), session.parked_at))
            })
            .min_by_key(|(_, at)| *at);
        let Some((key, _)) = oldest else { break };
        let Some(mut sessions) = guard.remove(&key) else {
            break;
        };
        total = total.saturating_sub(sessions.len());
        for mut session in sessions.drain(..) {
            session.close();
        }
    }
}

fn expired(session: &H2Session, now: Instant) -> bool {
    session
        .parked_at
        .is_some_and(|at| now.saturating_duration_since(at) >= IDLE_TTL)
}

/// Drop parked sessions whose reactor no longer has an owner. Parked sessions
/// hold only `Weak` transport references, so a zero strong count means the
/// runtime is gone and its fds can be closed without touching a reactor.
fn prune_dead(guard: &mut HashMap<(usize, SessionKey), Vec<H2Session>>) {
    guard.retain(|_, sessions| {
        sessions.retain(|session| session.reactor.strong_count() > 0);
        !sessions.is_empty()
    });
}

fn pool() -> &'static Mutex<HashMap<(usize, SessionKey), Vec<H2Session>>> {
    static POOL: OnceLock<Mutex<HashMap<(usize, SessionKey), Vec<H2Session>>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock() -> MutexGuard<'static, HashMap<(usize, SessionKey), Vec<H2Session>>> {
    pool().lock().unwrap_or_else(|e| e.into_inner())
}

/// Reap fresh completions, route watched ones into the retained set, and hand
/// everything else back to the next engine tick.
pub(crate) fn route_fresh(reactor: &Reactor) {
    let mut scratch = Vec::new();
    reactor.drain_fresh(&mut scratch);
    reactor.defer(scratch);
    retire::progress(reactor);
}

/// Whether a failure on a reused connection is worth one fresh retry.
pub(crate) fn retryable(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::NotConnected
            | io::ErrorKind::WriteZero
    )
}

/// Build the client request field block: pseudo-headers derived from `url`, plus
/// the caller's headers with the connection-specific ones stripped (HTTP/2
/// forbids them). Names are lowercased as HPACK requires.
pub(crate) fn build_request(request: &FetchRequest, url: &Url) -> io::Result<H2Request> {
    let mut fields = Vec::with_capacity(request.headers.len() + 4);
    fields.push((
        b":method".to_vec(),
        request.method.as_str().as_bytes().to_vec(),
    ));
    fields.push((b":scheme".to_vec(), url.scheme.as_bytes().to_vec()));
    fields.push((b":authority".to_vec(), url.host_header().into_bytes()));
    fields.push((b":path".to_vec(), url.request_target().into_bytes()));
    for (name, value) in request.headers.iter() {
        if is_connection_header(name) {
            continue;
        }
        fields.push((name.to_ascii_lowercase().into_bytes(), value.to_vec()));
    }
    Ok(H2Request {
        fields,
        body: request.body.clone(),
    })
}

fn is_connection_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host" | "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade"
    )
}

#[cfg(test)]
mod tests {
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::UnixStream;

    use rt_ring::{FdRef, Op};

    use super::*;
    use rt_http_common::arena::{self, SlotArena};

    fn run<F: std::future::Future>(f: F) -> F::Output {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .expect("build tokio runtime");
        rt.block_on(f)
    }

    fn session_on(reactor: &Arc<Reactor>) -> (H2Session, i32) {
        arena::ensure_recv_arena(reactor).expect("recv arena");
        let (sock, peer) = UnixStream::pair().expect("socketpair");
        sock.set_nonblocking(true).expect("nonblocking");
        let fd = sock.as_raw_fd();
        let recv_op = reactor
            .submit(Op::Recv { fd: FdRef::raw(fd) })
            .expect("recv");
        let tx = SlotArena::new(
            Arc::clone(reactor),
            arena::TX_SLOT,
            super::super::CLIENT_TX_COUNT,
        )
        .expect("tx arena");
        let link = Link::clear(reactor, fd, recv_op, tx);
        std::mem::forget(sock);
        std::mem::forget(peer);
        (
            H2Session::new(SessionKey::new("http", "test", 80, "h2"), reactor, link),
            fd,
        )
    }

    async fn settle(reactor: &Reactor) {
        for _ in 0..100 {
            let _ = reactor.wait(Duration::from_millis(10)).await;
            route_fresh(reactor);
            if reactor.watched_ops() == 0 {
                return;
            }
        }
    }

    #[test]
    fn close_unwatches_a_pending_send() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            let (mut session, _fd) = session_on(&reactor);
            let pending = reactor
                .submit(Op::Timeout {
                    duration: Duration::from_secs(30),
                })
                .expect("timeout");
            reactor.watch_op(pending);
            session.inflight = Some(Inflight {
                op: pending,
                total: 1,
                sent: 0,
                deadline: Instant::now() + Duration::from_secs(30),
            });
            assert_eq!(reactor.watched_ops(), 2, "recv + send are watched");
            session.close();
            settle(&reactor).await;
            assert_eq!(reactor.watched_ops(), 0, "close must settle every op");
        });
    }

    #[test]
    fn close_prunes_a_completed_but_unconsumed_send() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            let (mut session, _fd) = session_on(&reactor);
            let done = reactor.submit(Op::Nop).expect("nop");
            reactor.watch_op(done);
            reactor.drain(&mut Vec::new());
            assert_eq!(reactor.retained_completions(), 1, "send completed");
            session.inflight = Some(Inflight {
                op: done,
                total: 1,
                sent: 0,
                deadline: Instant::now() + Duration::from_secs(30),
            });
            session.close();
            settle(&reactor).await;
            assert_eq!(reactor.watched_ops(), 0, "close must settle every op");
            assert_eq!(
                reactor.retained_completions(),
                0,
                "close must drop parked completions"
            );
        });
    }

    #[test]
    fn a_parked_session_observes_fin_before_reuse() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            arena::ensure_recv_arena(&reactor).expect("recv arena");
            let (sock, peer) = UnixStream::pair().expect("socketpair");
            sock.set_nonblocking(true).expect("nonblocking");
            let fd = sock.as_raw_fd();
            let recv_op = reactor
                .submit(Op::Recv { fd: FdRef::raw(fd) })
                .expect("recv");
            let tx = SlotArena::new(
                Arc::clone(&reactor),
                arena::TX_SLOT,
                super::super::CLIENT_TX_COUNT,
            )
            .expect("tx arena");
            let link = Link::clear(&reactor, fd, recv_op, tx);
            let mut session =
                H2Session::new(SessionKey::new("http", "test", 80, "h2"), &reactor, link);
            session.pause();
            peer.shutdown(std::net::Shutdown::Write).expect("fin");
            for _ in 0..100 {
                let _ = reactor.wait(Duration::from_millis(10)).await;
                reactor.drain(&mut Vec::new());
                if reactor.retained_completions() > 0 {
                    break;
                }
            }
            session.resume().expect("resume");
            let _ = session.pump();
            assert!(session.link.eof(), "a parked session must see the peer FIN");
            assert!(!session.reusable(), "a closed peer is not reusable");
            session.close();
            settle(&reactor).await;
            std::mem::forget(sock);
            std::mem::forget(peer);
        });
    }

    #[test]
    fn a_parked_session_does_not_pin_its_reactor() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            let weak = Arc::downgrade(&reactor);
            let key = SessionKey::new("http", "test", 80, "h2");
            let (session, _fd) = session_on(&reactor);
            put(session);

            for _ in 0..100 {
                if weak.strong_count() == 1 {
                    break;
                }
                let _ = reactor.wait(Duration::from_millis(5)).await;
                reactor.drain(&mut Vec::new());
                sweep_idle(&reactor);
            }
            assert_eq!(
                weak.strong_count(),
                1,
                "the idle sweep must release the tx arena"
            );

            drop(reactor);

            assert_eq!(
                weak.strong_count(),
                0,
                "a parked session must not pin the reactor"
            );

            let mut guard = lock();
            if let Some(mut sessions) = guard.remove(&(weak.as_ptr() as usize, key)) {
                sessions.clear();
            }
        });
    }

    #[test]
    fn a_stalled_send_times_out() {
        run(async {
            let reactor = Arc::new(Reactor::new(64).expect("reactor"));
            let (mut session, _fd) = session_on(&reactor);
            let stalled = reactor
                .submit(Op::Timeout {
                    duration: Duration::from_secs(30),
                })
                .expect("timeout");
            reactor.watch_op(stalled);
            session.inflight = Some(Inflight {
                op: stalled,
                total: 1,
                sent: 0,
                deadline: Instant::now() - Duration::from_millis(1),
            });
            let e = session.pump().expect_err("a stalled send must fail");
            assert_eq!(e.kind(), io::ErrorKind::TimedOut);
            session.close();
            settle(&reactor).await;
            assert_eq!(reactor.watched_ops(), 0, "close settles the stalled send");
        });
    }
}

pub(crate) fn into_headers(pairs: Vec<(String, String)>) -> Headers {
    let mut headers = Headers::with_capacity(pairs.len());
    for (name, value) in pairs {
        headers.append(name, value.into_bytes());
    }
    headers
}

pub(crate) fn into_response(response: H2Response) -> FetchedResponse {
    let mut headers = Headers::with_capacity(response.headers.len());
    for (name, value) in response.headers {
        headers.append(name, value.into_bytes());
    }
    FetchedResponse {
        status: response.status,
        reason: response.reason,
        // `rt_net::Version` has no HTTP/2 variant, and `fetch` callers never
        // observe this field (the engine's reply drops it).
        version: Version::Http11,
        headers,
        body: rt_net::FetchedBody::Owned(response.body),
    }
}

pub(crate) fn eof() -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        "rt-http fetch: connection closed before the response completed",
    )
}

pub(crate) fn timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "rt-http fetch: HTTP/2 response timed out",
    )
}
