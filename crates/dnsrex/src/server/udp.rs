use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::os::unix::io::AsRawFd;
use std::sync::Arc;
use std::time::Duration;

use rt_ring::net::{recvmsg_source, sockaddr_bytes};
use rt_ring::{
    BufRef, FdRef, Op, OpId, Reactor, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN,
};
use socket2::{Domain, Protocol, Socket, Type};

use super::tx::TxArena;
use super::Shared;

const UDP_SLOT: usize = 65_536 + RECVMSG_HEADER_LEN as usize + RECVMSG_NAME_LEN as usize;
const UDP_COUNT: usize = 64;
const TX_SLOT: usize = 65_536;
const TX_COUNT: usize = 64;

pub struct UdpListener {
    socket: Socket,
    local: SocketAddr,
}

impl UdpListener {
    pub fn bind(addr: SocketAddr) -> io::Result<Self> {
        let domain = if addr.is_ipv4() {
            Domain::IPV4
        } else {
            Domain::IPV6
        };
        let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
        if addr.is_ipv6() {
            socket.set_only_v6(true)?;
        }
        socket.set_reuse_address(true)?;
        socket.set_nonblocking(true)?;
        socket.bind(&addr.into())?;
        let local = socket.local_addr()?.as_socket().unwrap_or(addr);
        Ok(Self { socket, local })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    fn fd(&self) -> i32 {
        self.socket.as_raw_fd()
    }
}

struct Recv {
    op: OpId,
    fd: i32,
}

pub async fn serve(listeners: Vec<UdpListener>, shared: Arc<Shared>) -> io::Result<()> {
    if listeners.is_empty() {
        return Ok(());
    }
    let reactor = Arc::new(Reactor::new(1024)?);
    reactor.ensure_udp_recv_arena(UDP_SLOT, UDP_COUNT)?;
    let mut tx = TxArena::new(Arc::clone(&reactor), TX_SLOT, TX_COUNT)?;
    let mut recvs = Vec::with_capacity(listeners.len());
    for listener in &listeners {
        let fd = listener.fd();
        let op = reactor.submit(Op::RecvMsg {
            fd: FdRef::raw(fd),
        })?;
        recvs.push(Recv { op, fd });
    }
    let _keep_alive = listeners;

    let mut completions = Vec::new();
    let mut refs = Vec::new();
    let mut sends: HashMap<OpId, u32> = HashMap::new();
    while !shared.stopped() {
        reactor.wait(Duration::from_millis(100)).await?;
        completions.clear();
        reactor.drain(&mut completions);
        for completion in completions.drain(..) {
            if let Some(slot) = sends.remove(&completion.op) {
                tx.free(slot);
                continue;
            }
            let Some(index) = recvs.iter().position(|recv| recv.op == completion.op) else {
                continue;
            };
            let fd = recvs[index].fd;
            refs.clear();
            reactor.take_refs_into(completion.op, &mut refs);
            for buf in refs.drain(..) {
                receive(&reactor, &mut tx, &mut sends, fd, buf, &shared);
                reactor.release(buf);
            }
            if completion.result < 0 {
                shared
                    .stats
                    .udp_drops
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                rearm(&reactor, &mut recvs[index])?;
                continue;
            }
            if !io_uring::cqueue::more(completion.flags) {
                rearm(&reactor, &mut recvs[index])?;
            }
        }
        reactor.reclaim();
    }
    Ok(())
}

fn rearm(reactor: &Reactor, recv: &mut Recv) -> io::Result<()> {
    recv.op = reactor.submit(Op::RecvMsg {
        fd: FdRef::raw(recv.fd),
    })?;
    Ok(())
}

fn receive(
    reactor: &Reactor,
    tx: &mut TxArena,
    sends: &mut HashMap<OpId, u32>,
    fd: i32,
    buf: BufRef,
    shared: &Shared,
) {
    let arena = reactor.arena(buf.arena);
    let start = buf.offset as usize;
    let end = start.saturating_add(buf.len as usize);
    let Some(payload) = arena.get(start..end) else {
        return;
    };
    let Some(from) = recvmsg_source(arena, buf) else {
        return;
    };
    shared
        .stats
        .udp_queries
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let db = shared.current();
    let response = super::handle(payload, &db, false);
    let Some(slot) = tx.alloc() else {
        shared
            .stats
            .udp_drops
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return;
    };
    if response.len() > TX_SLOT {
        tx.free(slot);
        shared
            .stats
            .udp_drops
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return;
    }
    tx.slice_mut(slot, response.len()).copy_from_slice(&response);
    let buf = tx.buf_ref(slot, response.len());
    match reactor.submit_batched(Op::SendTo {
        fd: FdRef::raw(fd),
        buf,
        addr: sockaddr_bytes(from),
    }) {
        Ok(op) => {
            sends.insert(op, slot);
            shared
                .stats
                .udp_responses
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Err(_) => {
            tx.free(slot);
            shared
                .stats
                .udp_drops
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

