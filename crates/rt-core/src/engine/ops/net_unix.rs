//! Unix socket ops (`op_net_unix_*`).
//!
//! A connected Unix stream socket lives in a registry in `OpState`, keyed by
//! the id `op_net_unix_connect` returns. Sends and receives drive the reactor
//! (`Op::SendMsgFd` / `Op::RecvMsgFd`), return payload bytes as arena `BufRef`s
//! and descriptors as raw fd numbers owned by JS (close with
//! `op_net_unix_close_fd`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deno_core::op2;
use deno_core::OpState;
use rt_net::{CancelToken, UnixAddress, UnixSocket};
use rt_ring::Op;

mod dgram;
mod listener;
mod tcp_connect;
pub(crate) use dgram::*;
pub(crate) use listener::*;
pub(crate) use tcp_connect::*;

use super::super::wire::BodyBytes;
use super::super::{BufRefArg, RuntimeState};

#[derive(Default)]
pub(crate) struct UnixRegistry {
    next: u32,
    sockets: HashMap<u32, UnixSocket>,
    busy: HashSet<u32>,
    closed: HashSet<u32>,
    cancels: HashMap<u32, Arc<CancelToken>>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixConnectArgs {
    #[serde(default)]
    path: Option<String>,
    #[serde(rename = "abstract", default)]
    abstract_addr: Option<String>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixIdArgs {
    id: u32,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixSendArgs {
    id: u32,
    #[serde(default)]
    data: Option<BodyBytes>,
    #[serde(default)]
    fds: Vec<i32>,
    #[serde(default, rename = "timeoutMs")]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Deserialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixRecvArgs {
    id: u32,
    #[serde(default, rename = "timeoutMs")]
    timeout_ms: Option<u64>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixIdReply {
    pub(crate) id: u32,
    pub(crate) fd: i32,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixSendReply {
    pub(crate) n: usize,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixRecvReply {
    pub(crate) data: BufRefArg,
    pub(crate) fds: Vec<i32>,
}

#[derive(deno_core::serde::Serialize)]
#[serde(crate = "deno_core::serde")]
pub(crate) struct UnixOk {
    pub(crate) ok: bool,
}

/// `op_net_unix_connect` — connect to a Unix stream path or abstract address.
#[op2]
#[serde]
pub(crate) async fn op_net_unix_connect(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixConnectArgs,
) -> Result<UnixIdReply, io::Error> {
    let address = unix_address(args)?;
    let reactor = Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor);
    let socket = UnixSocket::connect(reactor, &address).await?;
    let token = socket.cancel_token();
    let fd = socket.local_fd().unwrap_or(-1);
    let mut op_state = state.borrow_mut();
    let id = with_unix(&mut op_state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        registry.sockets.insert(id, socket);
        registry.cancels.insert(id, token);
        id
    });
    Ok(UnixIdReply { id, fd })
}

/// `op_net_unix_send` — send bytes and optional descriptors.
#[op2]
#[serde]
pub(crate) async fn op_net_unix_send(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixSendArgs,
) -> Result<UnixSendReply, io::Error> {
    let data = args.data.map(|bytes| bytes.0).unwrap_or_default();
    let deadline = deadline_after(args.timeout_ms);
    let (mut socket, _cancel) = take_socket(&state, args.id)?;
    let result = socket.send_msg(&data, &args.fds, deadline).await;
    put_socket(&state, args.id, socket);
    result.map(|n| UnixSendReply { n })
}

/// `op_net_unix_recv` — await one recvmsg; returns bytes and passed descriptors.
#[op2]
#[serde]
pub(crate) async fn op_net_unix_recv(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixRecvArgs,
) -> Result<Option<UnixRecvReply>, io::Error> {
    let deadline = deadline_after(args.timeout_ms);
    let (mut socket, cancel) = take_socket(&state, args.id)?;
    let result = if args.timeout_ms == Some(0) {
        socket.recv_msg_try().await
    } else {
        socket.recv_msg(deadline).await
    };
    if cancel.is_cancelled() {
        if let Ok(Some(message)) = result {
            socket.release_message(message);
        }
        socket.close().await;
        finish_cancelled(&state, args.id);
        return Ok(None);
    }
    put_socket(&state, args.id, socket);
    let message = match result? {
        Some(message) => message,
        None => return Ok(None),
    };
    let fds = message
        .fds
        .into_iter()
        .map(std::os::unix::io::IntoRawFd::into_raw_fd)
        .collect();
    Ok(Some(UnixRecvReply {
        data: BufRefArg::from(message.data),
        fds,
    }))
}

/// `op_net_unix_cancel` — interrupt a pending receive without closing.
#[op2(fast)]
pub(crate) fn op_net_unix_cancel(state: &mut OpState, id: u32) -> Result<(), io::Error> {
    let reactor = Arc::clone(&state.borrow::<RuntimeState>().reactor);
    let op = with_unix(state, |registry| {
        registry.cancels.get(&id).and_then(|token| token.interrupt())
    });
    if let Some(op) = op {
        let _ = reactor.submit(Op::Cancel { target: op });
    }
    Ok(())
}

/// `op_net_unix_close_fd` — close a descriptor received from `recvmsg`.
#[op2(fast)]
pub(crate) fn op_net_unix_close_fd(fd: i32) -> Result<(), io::Error> {
    rt_net::unix::close_fd(fd)
}

/// `op_net_unix_close` — cancel any receive and close the socket.
#[op2]
#[serde]
pub(crate) async fn op_net_unix_close(
    state: Rc<RefCell<OpState>>,
    #[serde] args: UnixIdArgs,
) -> Result<UnixOk, io::Error> {
    let reactor = Arc::clone(&state.borrow().borrow::<RuntimeState>().reactor);
    let socket = {
        let mut op_state = state.borrow_mut();
        with_unix(&mut op_state, |registry| {
            if let Some(token) = registry.cancels.remove(&args.id) {
                if let Some(op) = token.cancel() {
                    let _ = reactor.submit(Op::Cancel { target: op });
                }
            }
            match registry.sockets.remove(&args.id) {
                Some(socket) => Some(socket),
                None => {
                    if registry.busy.contains(&args.id) {
                        registry.closed.insert(args.id);
                    }
                    None
                }
            }
        })
    };
    if let Some(mut socket) = socket {
        socket.close().await;
    }
    Ok(UnixOk { ok: true })
}

fn unix_address(args: UnixConnectArgs) -> io::Result<UnixAddress> {
    let path = args.path.filter(|value| !value.is_empty());
    let abstract_addr = args
        .abstract_addr
        .filter(|value| !value.is_empty());
    match (path, abstract_addr) {
        (Some(path), None) => Ok(UnixAddress::Path(path)),
        (None, Some(name)) => Ok(UnixAddress::Abstract(name)),
        _ => Err(invalid("connect needs exactly one of path or abstract")),
    }
}

fn deadline_after(timeout_ms: Option<u64>) -> Option<Instant> {
    timeout_ms.map(|ms| Instant::now() + Duration::from_millis(ms))
}

fn with_unix<R>(state: &mut OpState, f: impl FnOnce(&mut UnixRegistry) -> R) -> R {
    if !state.has::<UnixRegistry>() {
        state.put(UnixRegistry::default());
    }
    f(state.borrow_mut::<UnixRegistry>())
}

pub(super) fn register_socket(state: &Rc<RefCell<OpState>>, socket: UnixSocket) -> u32 {
    let token = socket.cancel_token();
    let mut op_state = state.borrow_mut();
    with_unix(&mut op_state, |registry| {
        let id = registry.next;
        registry.next = registry.next.wrapping_add(1).max(1);
        registry.sockets.insert(id, socket);
        registry.cancels.insert(id, token);
        id
    })
}

fn take_socket(
    state: &Rc<RefCell<OpState>>,
    id: u32,
) -> io::Result<(UnixSocket, Arc<CancelToken>)> {
    let mut state = state.borrow_mut();
    with_unix(&mut state, |registry| match registry.sockets.remove(&id) {
        Some(socket) => {
            let token = registry
                .cancels
                .get(&id)
                .cloned()
                .ok_or_else(|| not_found(id))?;
            registry.busy.insert(id);
            Ok((socket, token))
        }
        None if registry.busy.contains(&id) => Err(busy(id)),
        None => Err(not_found(id)),
    })
}

fn put_socket(state: &Rc<RefCell<OpState>>, id: u32, socket: UnixSocket) {
    let mut state = state.borrow_mut();
    with_unix(&mut state, |registry| {
        registry.busy.remove(&id);
        let closed = registry.closed.remove(&id);
        if !closed {
            registry.sockets.insert(id, socket);
        }
    });
}

fn finish_cancelled(state: &Rc<RefCell<OpState>>, id: u32) {
    let mut state = state.borrow_mut();
    with_unix(&mut state, |registry| {
        registry.busy.remove(&id);
        registry.closed.remove(&id);
        registry.cancels.remove(&id);
    });
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("rt:net unix: {message}"),
    )
}

fn busy(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        format!("rt:net unix: socket {id} has an operation in flight"),
    )
}

fn not_found(id: u32) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("rt:net unix: unknown socket {id}"),
    )
}
