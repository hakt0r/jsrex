use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::time::Instant;

use rt_ring::{BufRef, FdRef, Op, OpId, Reactor};

use rt_net_common::arena::{self, TxArena};
use rt_net_common::http::Headers;
use rt_net_common::sys;
use rt_net_common::url::Url;

use super::body::{
    choose_source, slot_bytes, spawn, timeout, unexpected_eof, Cur, Opened, Source, IDLE_WAIT,
};
use super::guard::{Refs, Slot};
use super::head::{parse_head, ParsedHead};
use super::transfer::{connect_any, send_request};
use super::{cancel_and_reap, FetchRequest, CLIENT_TX_COUNT};

/// A live response head plus the id of the body stream it registered.
pub struct Started {
    pub id: u64,
    pub status: u16,
    pub reason: String,
    pub headers: Headers,
}

/// Open an `http` request, parse the response head, and register the body as a
/// pullable stream. The body is a `BufRef` per chunk unless it is chunked or its
/// head was stitched across receive slots (contracts.md §7).
pub async fn start(reactor: &Arc<Reactor>, request: &FetchRequest) -> io::Result<Started> {
    let url = Url::parse(&request.url)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
    if url.scheme != "http" {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("rt-net fetch: scheme {:?} requires TLS", url.scheme),
        ));
    }
    let addrs = crate::dns::resolve(&url.host, url.port).await?;
    let deadline = Instant::now() + request.timeout;

    arena::ensure_recv_arena(reactor)?;
    let mut tx = TxArena::new(Arc::clone(reactor), arena::TX_SLOT, CLIENT_TX_COUNT)?;
    let fd = connect_any(reactor, &addrs, deadline).await?;
    if let Err(e) = send_request(reactor, &mut tx, fd, request, &url, deadline).await {
        sys::close(fd);
        return Err(e);
    }
    let recv_op = match reactor.submit(Op::Recv { fd: FdRef::raw(fd) }) {
        Ok(op) => op,
        Err(e) => {
            sys::close(fd);
            return Err(e);
        }
    };

    match read_head(reactor, recv_op, deadline).await {
        Ok((head, source, cur, pre, pending, copied)) => {
            let id = spawn(
                Arc::clone(reactor),
                fd,
                recv_op,
                request.timeout,
                Opened {
                    source,
                    cur,
                    pre,
                    pending,
                    copied,
                    deadline,
                },
            );
            Ok(Started {
                id,
                status: head.status,
                reason: head.reason,
                headers: head.headers,
            })
        }
        Err(e) => {
            cancel_and_reap(reactor, recv_op).await;
            sys::close(fd);
            Err(e)
        }
    }
}

/// Read response slots until the head is complete, returning the parsed head
/// plus the body source and any bytes already received.
async fn read_head(
    reactor: &Reactor,
    recv_op: OpId,
    deadline: Instant,
) -> io::Result<(
    ParsedHead,
    Source,
    Option<Cur>,
    Vec<u8>,
    VecDeque<BufRef>,
    bool,
)> {
    let mut pending = Refs::new(reactor);
    pending.extend(read_slots(reactor, recv_op, deadline).await?);
    let mut staged: Vec<u8> = Vec::new();
    let mut stitched = false;
    let mut cur = None;
    let mut pre = Vec::new();
    let (head, source) = loop {
        let Some(first) = pending.pop_front() else {
            pending.extend(read_slots(reactor, recv_op, deadline).await?);
            continue;
        };
        let mut slot = Slot::new(reactor, first);
        let parsed = if stitched {
            staged.extend_from_slice(slot_bytes(reactor, slot.get()));
            parse_head(&staged).map_err(parse_error)?
        } else {
            parse_head(slot_bytes(reactor, slot.get())).map_err(parse_error)?
        };
        let Some(head) = parsed else {
            if !stitched {
                staged.extend_from_slice(slot_bytes(reactor, slot.get()));
                stitched = true;
            }
            slot.release();
            continue;
        };
        let source = choose_source(&head);
        if stitched || matches!(source, Source::Copied(_)) {
            pre = if stitched {
                staged[head.head_len..].to_vec()
            } else {
                slot_bytes(reactor, slot.get())[head.head_len..].to_vec()
            };
            slot.release();
        } else {
            cur = Some(Cur {
                buf: slot.take(),
                pos: head.head_len,
            });
        }
        break (head, source);
    };
    let copied = stitched || matches!(source, Source::Copied(_));
    Ok((head, source, cur, pre, pending.take(), copied))
}

async fn read_slots(
    reactor: &Reactor,
    recv_op: OpId,
    deadline: Instant,
) -> io::Result<Vec<BufRef>> {
    reactor.watch_op(recv_op);
    let mut scratch = Vec::new();
    loop {
        let mut got = false;
        let mut eof = false;
        let mut error = None;
        while let Some(c) = reactor.take_completion(recv_op) {
            if c.result > 0 {
                got = true;
            } else if c.result == 0 {
                eof = true;
            } else if c.result != -libc::ENOBUFS {
                error = Some(c.result);
            }
        }
        if got {
            return Ok(reactor.take_refs(recv_op));
        }
        if let Some(r) = error {
            reactor.unwatch_op(recv_op);
            return Err(io::Error::from_raw_os_error(-r));
        }
        if eof {
            reactor.unwatch_op(recv_op);
            return Err(unexpected_eof());
        }
        if Instant::now() >= deadline {
            reactor.unwatch_op(recv_op);
            return Err(timeout());
        }
        reactor.wait(IDLE_WAIT).await?;
        reactor.drain_fresh(&mut scratch);
        reactor.defer(std::mem::take(&mut scratch));
    }
}

fn parse_error(e: rt_net_common::http::ParseError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}
