use std::collections::VecDeque;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rt_net::{FetchRequest, FetchedResponse, Url};
use rt_ring::{BufRef, FdRef, Op, OpId, Reactor};

use super::retire::ConnectionOwner;
use super::wire::send_timeout;

fn parked() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "rt-http: session is parked")
}

/// Account for an h2 send completion, resubmitting the remainder on a partial
/// send. Returns whether the whole buffer has now been sent.
fn send_progress(client: &mut TlsClient, inf: &mut Inflight, result: i32) -> io::Result<bool> {
    if result <= 0 {
        return Err(if result < 0 {
            io::Error::from_raw_os_error(-result)
        } else {
            io::Error::new(
                io::ErrorKind::WriteZero,
                "rt-http fetch: peer closed while sending",
            )
        });
    }
    inf.sent += result as u32;
    inf.deadline = Instant::now() + SEND_DEADLINE;
    if inf.sent >= inf.total {
        return Ok(true);
    }
    let buf = client.tx.as_ref().ok_or_else(parked)?.buf_ref(
        0,
        inf.sent as usize,
        (inf.total - inf.sent) as usize,
    );
    let reactor = client.owner.reactor()?;
    reactor.unwatch_op(inf.op);
    inf.op = reactor.submit(Op::Send {
        fd: FdRef::raw(client.owner.fd),
        buf,
    })?;
    reactor.watch_op(inf.op);
    client.owner.set_send(Some(inf.op));
    Ok(false)
}

fn take_send_completions(
    client: &mut TlsClient,
    inflight: &mut Option<Inflight>,
) -> io::Result<bool> {
    let Some(inf) = inflight.as_mut() else {
        return Ok(false);
    };
    let mut sent_done = false;
    let reactor = client.owner.reactor()?;
    while let Some(c) = reactor.take_completion(inf.op) {
        if send_progress(client, inf, c.result)? {
            sent_done = true;
        }
    }
    if sent_done {
        reactor.unwatch_op(inf.op);
        client.owner.set_send(None);
        *inflight = None;
        return Ok(true);
    }
    if Instant::now() >= inf.deadline {
        return Err(send_timeout());
    }
    Ok(false)
}

use rt_http_common::arena::{self, SlotArena};
use rt_http_common::tls::{CipherOut, TlsConn};

use super::session::{route_fresh, Inflight};
use super::upload;
use super::wire::{await_op, chunk_frame, serialize_head};
use super::CLIENT_TX_COUNT;
use super::SEND_DEADLINE;

/// A head-plus-body pair this small is concatenated before the write so it
/// stays in one TLS record — the server then stages the body as an arena range
/// (zero-copy, CONTRACTS §7). Larger bodies are written in two parts to keep the
/// caller's buffer uncopied.
const ZERO_COPY_BODY_MAX: usize = 16 * 1024;

pub(crate) struct TlsClient {
    pub(crate) owner: ConnectionOwner,
    pub(crate) tls: TlsConn,
    pub(crate) cipher: VecDeque<BufRef>,
    pub(crate) cipher_off: usize,
    pub(crate) tx: Option<SlotArena>,
    pub(crate) eof: bool,
    /// The provided-buffer ring was dry on the last recv; do not re-arm until a
    /// buffer has had a chance to return.
    pub(crate) starved: bool,
}

mod tlsclient;
