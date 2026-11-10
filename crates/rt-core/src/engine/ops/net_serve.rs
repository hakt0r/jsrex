use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use deno_core::op2;
use deno_core::OpState;
use tokio::sync::Notify;

use super::super::super::server::{AcceptPool, NetBind, NetServer};
use super::super::super::RuntimeState;
use super::{forget_server, unknown_server, ServeArgs, ServeReply};

const ADOPTED_WAIT_MS: u64 = 16;

static ADOPT_NOTIFY: Notify = Notify::const_new();
static CLOSED_CHANNELS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static SERVER_CHANNELS: OnceLock<Mutex<HashMap<(std::thread::ThreadId, u32), ServerChannel>>> =
    OnceLock::new();

/// `op_net_serve` — bind an HTTP/1.1 listener on the reactor.
///
/// Returns `{ id, port }`; `rt:net` keeps the `id` and exposes the
/// `connectionCount` signal. Requests are served by the *JS* handler: each tick
/// the loop hands drained requests to `__dispatch` and submits the responses back
/// through `op_net_respond` (see [`NetServer`]).
#[op2]
#[serde]
pub(crate) fn op_net_serve(
    state: &mut OpState,
    #[serde] args: ServeArgs,
) -> Result<ServeReply, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let bind = if let Some(path) = &args.unix {
        NetBind::Unix(PathBuf::from(path))
    } else {
        let host = args.host.as_deref().unwrap_or("127.0.0.1");
        let ip: IpAddr = host.parse().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        NetBind::Tcp(SocketAddr::new(ip, args.port.unwrap_or(0)))
    };
    if args.threads.unwrap_or(1) > 1 {
        // An acceptor pool: it only accepts and hands every socket to the named
        // handoff channel. The serving runtimes adopt from that channel, so the
        // pool never builds one itself and never runs the JS handler.
        let channel = args.pass_to.clone().ok_or_else(needs_channel)?;
        return serve_threads(rt, bind, args.threads.unwrap_or(1), channel);
    }
    let sender = args.adopt.is_none();
    let handoff_channel = args.adopt.clone().or_else(|| args.pass_to.clone());
    let server = if let Some(channel) = args.adopt {
        // Adopt-only server: no listener; connections arrive over the channel.
        NetServer::adopt_server(Arc::clone(&rt.reactor), channel, &mut rt.signals)?
    } else if let Some(channel) = args.pass_to {
        // Dispatcher: accept, then immediately hand the socket to a worker.
        NetServer::dispatch_server(
            Arc::clone(&rt.reactor),
            bind,
            args.reuse_port.unwrap_or(false),
            channel,
            &mut rt.signals,
        )?
    } else {
        // `backlog` is accepted for surface compatibility; the std listeners use
        // the OS default backlog.
        let _ = args.backlog;
        NetServer::new(
            Arc::clone(&rt.reactor),
            bind,
            args.reuse_port.unwrap_or(false),
            &mut rt.signals,
        )?
    };
    let port = server.port;
    let id = rt.next_server;
    rt.next_server = rt.next_server.wrapping_add(1).max(1);
    if let Some(channel) = handoff_channel.as_deref() {
        remember_channel(id, channel, sender);
    }
    rt.servers.insert(id, server);
    Ok(ServeReply { id, port })
}

/// `op_net_handoff` — detach connection `conn` from `server` and pass it to a peer
/// over the named channel. Plain connections move on the descriptor plane
/// ([`rt_ring::net::handoff`], `SCM_RIGHTS`); an already-upgraded WebSocket moves
/// on the in-process state plane, carrying its frame-assembler state. The
/// connection is no longer owned by this server; it is closed here only after the
/// fd has been queued for the receiver (or the send failed, surfacing an error —
/// never a silent drop).
#[op2(fast)]
pub(crate) fn op_net_handoff(
    state: &mut OpState,
    server: u32,
    conn: u32,
    #[string] channel: String,
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.servers.get_mut(&server) else {
        return Err(unknown_server(server));
    };
    if server.is_ws(conn as u64) {
        return server.pass_connection_ws(conn as u64, &channel);
    }
    let fd = server.detach_connection(conn as u64)?;
    use std::os::fd::AsRawFd;
    rt_ring::net::handoff::send(&channel, fd.as_raw_fd())?;
    // `fd` drops here, closing our copy; the receiver holds its own via SCM_RIGHTS.
    ADOPT_NOTIFY.notify_waiters();
    Ok(())
}

/// `op_net_adopted` — connections adopted this tick already upgraded to
/// WebSocket, for `server.adopted()` to wrap as `ServerWebSocket`s.
#[op2]
#[serde]
pub(crate) fn op_net_adopted(state: &mut OpState, server: u32) -> Result<Vec<u32>, io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let Some(server) = rt.servers.get_mut(&server) else {
        return Err(unknown_server(server));
    };
    Ok(server
        .take_adopted_ws()
        .into_iter()
        .map(|id| id as u32)
        .collect())
}

/// Wait for WebSocket connections adopted over this server's channel, or for
/// the channel to close. One event per wake: the next tick drains the channel
/// and wakes the waiter; a closed channel returns `closed: true` so the JS
/// adopt loop ends without an AbortSignal.
#[op2]
#[serde]
pub(crate) async fn op_net_adopted_wait(
    state: Rc<RefCell<OpState>>,
    server: u32,
) -> Result<AdoptedWait, io::Error> {
    loop {
        let (ids, closed) = {
            let mut state = state.borrow_mut();
            let rt = &mut *state.borrow_mut::<RuntimeState>();
            let Some(net) = rt.servers.get_mut(&server) else {
                return Ok(AdoptedWait {
                    ids: Vec::new(),
                    closed: true,
                });
            };
            let ids: Vec<u32> = net
                .take_adopted_ws()
                .into_iter()
                .map(|id| id as u32)
                .collect();
            (ids, server_channel_closed(server))
        };
        if !ids.is_empty() || closed {
            return Ok(AdoptedWait { ids, closed });
        }
        tokio::select! {
            () = ADOPT_NOTIFY.notified() => {}
            () = tokio::time::sleep(Duration::from_millis(ADOPTED_WAIT_MS)) => {}
        }
    }
}

/// `op_net_connections` — the live connection count for a bound server.
#[op2(fast)]
pub(crate) fn op_net_connections(state: &mut OpState, server: u32) -> u32 {
    state
        .borrow::<RuntimeState>()
        .servers
        .get(&server)
        .map(|s| s.count)
        .unwrap_or(0)
}

/// `op_net_close` — drop a bound server (its listener closes on drop).
#[op2(fast)]
pub(crate) fn op_net_close(state: &mut OpState, server: u32) -> bool {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    rt.accept_pools.remove(&server);
    forget_server(server);
    let removed = match rt.servers.remove(&server) {
        Some(mut server) => {
            // Settle first: teardown releases external arenas into `released_ext`,
            // which must be drained afterwards or the pinned JS buffers leak.
            server.settle_all();
            for arena in server.take_released_ext() {
                rt.http_pinned.remove(&arena);
            }
            true
        }
        None => false,
    };
    if let Some(channel) = forget_channel(server) {
        if channel.sender {
            mark_channel_closed(&channel.name);
        } else {
            NetServer::discard_handoffs(&channel.name);
        }
    }
    ADOPT_NOTIFY.notify_waiters();
    removed
}

/// `serve({ threads: N })`: spawn `N` `SO_REUSEPORT` acceptor threads that hand
/// every accepted socket to `channel`. TCP only, and `port` must be explicit (the
/// pool shares one port). The pool is a pure acceptor: the handler runs on the
/// runtime(s) that adopt `channel` — the single shared-state runtime by default,
/// or the `N` workers `rt:net` spawns for `threads: N`.
fn serve_threads(
    rt: &mut RuntimeState,
    bind: NetBind,
    threads: usize,
    channel: String,
) -> io::Result<ServeReply> {
    let NetBind::Tcp(addr) = bind else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:net: serve({ threads }) requires a TCP host:port",
        ));
    };
    if addr.port() == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rt:net: serve({ threads }) needs an explicit non-zero port",
        ));
    }
    let id = rt.next_server;
    rt.next_server = rt.next_server.wrapping_add(1).max(1);
    remember_channel(id, &channel, true);
    let pool = AcceptPool::spawn(NetBind::Tcp(addr), threads, channel)?;
    rt.accept_pools.insert(id, pool);
    Ok(ServeReply {
        id,
        port: addr.port(),
    })
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct AdoptedWait {
    pub(crate) ids: Vec<u32>,
    pub(crate) closed: bool,
}

fn closed_channels() -> &'static Mutex<HashSet<String>> {
    CLOSED_CHANNELS.get_or_init(|| Mutex::new(HashSet::new()))
}

struct ServerChannel {
    name: String,
    /// Whether closing this server ends the channel (the pass/accept side, as
    /// opposed to an adopt-only server).
    sender: bool,
}

fn server_channels() -> &'static Mutex<HashMap<(std::thread::ThreadId, u32), ServerChannel>> {
    SERVER_CHANNELS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_channel(id: u32, channel: &str, sender: bool) {
    if sender {
        if let Ok(mut closed) = closed_channels().lock() {
            closed.remove(channel);
        }
    }
    if let Ok(mut map) = server_channels().lock() {
        map.insert(
            (std::thread::current().id(), id),
            ServerChannel {
                name: channel.to_owned(),
                sender,
            },
        );
    }
}

fn forget_channel(id: u32) -> Option<ServerChannel> {
    server_channels()
        .lock()
        .ok()?
        .remove(&(std::thread::current().id(), id))
}

fn mark_channel_closed(channel: &str) {
    if let Ok(mut closed) = closed_channels().lock() {
        closed.insert(channel.to_owned());
    }
    ADOPT_NOTIFY.notify_waiters();
}

fn server_channel_closed(id: u32) -> bool {
    let channel = server_channels().lock().ok().and_then(|map| {
        map.get(&(std::thread::current().id(), id))
            .map(|entry| entry.name.clone())
    });
    channel.is_some_and(|channel| {
        closed_channels()
            .lock()
            .map_or(false, |closed| closed.contains(&channel))
    })
}

fn needs_channel() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "rt:net: serve({ threads }) needs a passTo handoff channel",
    )
}
