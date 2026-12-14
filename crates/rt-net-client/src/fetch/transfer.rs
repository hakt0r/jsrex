use std::io;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use rt_ring::{BufRef, Completion, FdRef, Op, OpId, Reactor};

use rt_net_common::arena::TxArena;
use rt_net_common::http::{parse_response, Cursor, Headers, Version};
use rt_net_common::sys;
use rt_net_common::url::Url;

use super::upload;
use super::{FetchRequest, FetchedBody, FetchedResponse};

/// Try each resolved address in order, returning the first connected fd.
pub(crate) async fn connect_any(
    reactor: &Reactor,
    addrs: &[SocketAddr],
    deadline: Instant,
) -> io::Result<i32> {
    let mut last = io::Error::new(
        io::ErrorKind::NotFound,
        "rt-net fetch: no addresses to connect",
    );
    for &addr in addrs {
        match connect_one(reactor, addr, deadline).await {
            Ok(fd) => return Ok(fd),
            Err(error) => last = error,
        }
    }
    Err(last)
}

async fn connect_one(reactor: &Reactor, addr: SocketAddr, deadline: Instant) -> io::Result<i32> {
    let fd = sys::tcp_socket(addr)?;
    match connect(reactor, fd, addr, deadline).await {
        Ok(()) => Ok(fd),
        Err(error) => {
            sys::close(fd);
            Err(error)
        }
    }
}

async fn connect(
    reactor: &Reactor,
    fd: i32,
    addr: SocketAddr,
    deadline: Instant,
) -> io::Result<()> {
    let op = reactor.submit_watched(Op::Connect {
        fd: FdRef::raw(fd),
        addr: sys::tcp_sockaddr(addr),
    })?;
    let c = await_op(reactor, op, deadline).await?;
    if c.result == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(-c.result))
    }
}

/// Serialize and send the request from a transmit arena slot.
pub(crate) async fn send_request(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<()> {
    match request.body_stream {
        Some(id) => send_streamed(reactor, tx, fd, request, url, deadline, id).await,
        None => send_buffered(reactor, tx, fd, request, url, deadline).await,
    }
}

async fn send_buffered(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<()> {
    let head = request.body.len()
        + request
            .headers
            .iter()
            .map(|(name, value)| name.len() + value.len() + 4)
            .sum::<usize>()
        + 256;
    if head <= tx.slot_size() {
        return send_one_slot(reactor, tx, fd, request, url, deadline).await;
    }
    let mut bytes = Vec::with_capacity(head);
    serialize_request(request, url, &mut bytes);
    send_spans(reactor, tx, fd, &bytes, deadline).await
}

async fn send_streamed(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
    id: u32,
) -> io::Result<()> {
    let mut head = Vec::with_capacity(256);
    serialize_head(request, url, &mut head, true);
    send_spans(reactor, tx, fd, &head, deadline).await?;
    while let Some(bytes) = next_upload(id, deadline).await? {
        send_spans(reactor, tx, fd, &chunk_frame(&bytes), deadline).await?;
    }
    send_spans(reactor, tx, fd, b"0\r\n\r\n", deadline).await
}

async fn next_upload(id: u32, deadline: Instant) -> io::Result<Option<Vec<u8>>> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let wait = std::future::poll_fn(|cx| upload::poll_upload(id, cx));
    match tokio::time::timeout(remaining, wait).await {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "rt-net fetch: upload timed out",
        )),
    }
}

fn chunk_frame(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 16);
    out.extend_from_slice(format!("{:x}\r\n", bytes.len()).as_bytes());
    out.extend_from_slice(bytes);
    out.extend_from_slice(b"\r\n");
    out
}

async fn send_one_slot(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    request: &FetchRequest,
    url: &Url,
    deadline: Instant,
) -> io::Result<()> {
    let slot = alloc_slot(tx)?;
    let written = {
        let off = tx.slot_offset(slot);
        let slice = tx.slice_mut(off, tx.slot_size());
        let mut w = Cursor::new(slice);
        serialize_request(request, url, &mut w);
        w.len()
    };
    let result = send_slot(reactor, tx, fd, slot, written, deadline).await;
    tx.free(slot);
    result
}

async fn send_spans(
    reactor: &Reactor,
    tx: &mut TxArena,
    fd: i32,
    bytes: &[u8],
    deadline: Instant,
) -> io::Result<()> {
    for chunk in bytes.chunks(tx.slot_size()) {
        let slot = alloc_slot(tx)?;
        let off = tx.slot_offset(slot);
        tx.slice_mut(off, chunk.len()).copy_from_slice(chunk);
        let result = send_slot(reactor, tx, fd, slot, chunk.len(), deadline).await;
        tx.free(slot);
        result?;
    }
    Ok(())
}

fn alloc_slot(tx: &mut TxArena) -> io::Result<u32> {
    tx.alloc().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "rt-net fetch: transmit arena exhausted",
        )
    })
}

async fn send_slot(
    reactor: &Reactor,
    tx: &TxArena,
    fd: i32,
    slot: u32,
    written: usize,
    deadline: Instant,
) -> io::Result<()> {
    let mut sent = 0usize;
    while sent < written {
        let buf = tx.buf_ref(slot, sent, written - sent);
        let send = reactor.submit_watched(Op::Send {
            fd: FdRef::raw(fd),
            buf,
        })?;
        let completion = await_op(reactor, send, deadline).await?;
        if completion.result <= 0 {
            return Err(if completion.result < 0 {
                io::Error::from_raw_os_error(-completion.result)
            } else {
                io::Error::new(
                    io::ErrorKind::WriteZero,
                    "rt-net fetch: peer closed while sending",
                )
            });
        }
        sent += completion.result as usize;
    }
    Ok(())
}


/// A response head with owned metadata (copied bytes are header *metadata*, not
/// payload).
pub(crate) struct FetchedHead {
    status: u16,
    reason: String,
    version: Version,
    headers: Headers,
}



pub(crate) enum SlotBody {
    Empty,
    Arena { within: u32, len: u32 },
    Owned(Vec<u8>),
}











/// Stops watching an op on every exit path.
struct WatchGuard<'a> {
    reactor: &'a Reactor,
    op: OpId,
}

mod recv_response;
pub(crate) use recv_response::*;
