//! The two transports under an h2 session: cleartext (prior-knowledge h2c) and
//! TLS. Both feed decrypted plaintext to the shared driver and send its output.
//!
//! Receive/send completions are **watched** on the reactor rather than drained:
//! the engine drains the ring once per tick for every consumer, so a completion
//! it routes first must land in the retained set, not be lost.

use std::io;
use std::sync::Arc;
use std::time::Instant;

use rt_ring::{FdRef, Op, OpId, Reactor};

use rt_http_common::arena::{self, SlotArena};
use rt_http_common::http2::H2Client;
use rt_http_common::tls::CipherOut;

use crate::retire::ConnectionOwner;
use crate::tls_client::TlsClient;
use crate::wire::send_timeout;
use crate::CLIENT_TX_COUNT;

use super::route_fresh;
use crate::SEND_DEADLINE;

/// A send currently in flight on the transmit-arena slot.
pub(crate) struct Inflight {
    pub(crate) op: OpId,
    pub(crate) total: u32,
    pub(crate) sent: u32,
    pub(crate) deadline: Instant,
}

pub(crate) enum Link {
    Clear(ClearLink),
    Tls(TlsLink),
}

pub(crate) struct ClearLink {
    owner: ConnectionOwner,
    tx: Option<SlotArena>,
    out: Vec<u8>,
    eof: bool,
    starved: bool,
}

pub(crate) struct TlsLink {
    client: TlsClient,
    pending: Vec<u8>,
}

impl Link {
    pub(crate) fn clear(reactor: &Arc<Reactor>, fd: i32, recv_op: OpId, tx: SlotArena) -> Self {
        let owner = ConnectionOwner::new(reactor, fd, recv_op);
        Self::Clear(ClearLink {
            owner,
            tx: Some(tx),
            out: Vec::new(),
            eof: false,
            starved: false,
        })
    }

    pub(crate) fn tls(client: TlsClient) -> Self {
        Self::Tls(TlsLink {
            client,
            pending: Vec::new(),
        })
    }

    pub(crate) fn drive(
        &mut self,
        driver: &mut H2Client,
        inflight: &mut Option<Inflight>,
    ) -> io::Result<()> {
        match self {
            Self::Clear(link) => link.drive(driver, inflight),
            Self::Tls(link) => link.drive(driver, inflight),
        }
    }

    /// A parked connection keeps its recv armed, so a peer FIN is observed (and
    /// retired) before the session is handed out again.
    pub(crate) fn arm(&self) {
        match self {
            Self::Clear(link) => link.owner.watch_recv(),
            Self::Tls(link) => link.client.owner.watch_recv(),
        }
    }

    /// Release the transmit arena so a parked session holds no strong reactor
    /// reference through it. The driver must be idle with no send in flight.
    pub(crate) fn park(&mut self) {
        match self {
            Self::Clear(link) => link.tx = None,
            Self::Tls(link) => link.client.park(),
        }
    }

    /// Re-acquire the transmit arena on the reactor that still owns the session.
    pub(crate) fn resume(&mut self, reactor: &Arc<Reactor>) -> io::Result<()> {
        match self {
            Self::Clear(link) => link.resume(reactor),
            Self::Tls(link) => link.client.resume(reactor),
        }
    }

    pub(crate) fn settled(&self) -> bool {
        match self {
            Self::Clear(link) => link.out.is_empty(),
            Self::Tls(link) => link.pending.is_empty(),
        }
    }

    pub(crate) fn has_tx(&self) -> bool {
        match self {
            Self::Clear(link) => link.tx.is_some(),
            Self::Tls(link) => link.client.tx.is_some(),
        }
    }

    pub(crate) fn eof(&self) -> bool {
        match self {
            Self::Clear(link) => link.eof,
            Self::Tls(link) => link.client.eof,
        }
    }

    pub(crate) fn fd(&self) -> i32 {
        match self {
            Self::Clear(link) => link.owner.fd,
            Self::Tls(link) => link.client.owner.fd,
        }
    }

    pub(crate) fn recv_op(&self) -> OpId {
        match self {
            Self::Clear(link) => link.owner.recv_op,
            Self::Tls(link) => link.client.owner.recv_op,
        }
    }

    pub(crate) fn close_with(&mut self, send: Option<OpId>) {
        match self {
            Self::Clear(link) => link.owner.close_with(send),
            Self::Tls(link) => link.client.close_with(send),
        }
    }
}

fn parked() -> io::Error {
    io::Error::new(io::ErrorKind::NotConnected, "rt-http: session is parked")
}

impl ClearLink {
    fn resume(&mut self, reactor: &Arc<Reactor>) -> io::Result<()> {
        if self.tx.is_none() {
            self.tx = Some(SlotArena::new(
                Arc::clone(reactor),
                arena::TX_SLOT,
                CLIENT_TX_COUNT,
            )?);
        }
        Ok(())
    }

    fn drive(&mut self, driver: &mut H2Client, inflight: &mut Option<Inflight>) -> io::Result<()> {
        self.route(driver, inflight)?;
        self.out.extend(driver.take_out());
        self.flush_send(inflight)
    }

    fn route(&mut self, driver: &mut H2Client, inflight: &mut Option<Inflight>) -> io::Result<()> {
        let reactor = self.owner.reactor()?;
        if self.starved {
            self.owner.recv_op = reactor.submit(Op::Recv {
                fd: FdRef::raw(self.owner.fd),
            })?;
            self.owner.watch_recv();
            self.starved = false;
        }
        self.owner.watch_recv();
        if let Some(inf) = inflight.as_ref() {
            reactor.watch_op(inf.op);
        }
        for pass in 0..2 {
            let (mut got, mut eof, mut enobufs, mut ended) = (false, false, false, false);
            while let Some(c) = reactor.take_completion(self.owner.recv_op) {
                if c.result > 0 {
                    got = true;
                    ended |= !c.more();
                } else if c.result == -libc::ENOBUFS {
                    enobufs = true;
                } else {
                    eof = true;
                }
            }
            if got {
                for r in reactor.take_refs(self.owner.recv_op) {
                    let arena = reactor.arena(r.arena);
                    driver.feed(&arena[r.offset as usize..(r.offset + r.len) as usize])?;
                    reactor.release(r);
                }
            }
            if enobufs {
                self.starved = true;
                reactor.unwatch_op(self.owner.recv_op);
            } else if ended {
                self.owner.rearm_recv(&reactor)?;
            }
            let sent_done = self.take_send_completions(inflight)?;
            if pass == 0 {
                route_fresh(&reactor);
            }
            if !got && !eof && !enobufs && !sent_done {
                break;
            }
            self.eof |= eof;
        }
        Ok(())
    }

    fn take_send_completions(&mut self, inflight: &mut Option<Inflight>) -> io::Result<bool> {
        let Some(inf) = inflight.as_mut() else {
            return Ok(false);
        };
        let reactor = self.owner.reactor()?;
        let mut sent_done = false;
        while let Some(c) = reactor.take_completion(inf.op) {
            if self.send_progress(inf, c.result)? {
                sent_done = true;
            }
        }
        if sent_done {
            reactor.unwatch_op(inf.op);
            self.owner.set_send(None);
            *inflight = None;
            return Ok(true);
        }
        if Instant::now() >= inf.deadline {
            return Err(send_timeout());
        }
        Ok(false)
    }

    fn send_progress(&mut self, inf: &mut Inflight, result: i32) -> io::Result<bool> {
        if result <= 0 {
            return Err(if result < 0 {
                io::Error::from_raw_os_error(-result)
            } else {
                io::Error::new(
                    io::ErrorKind::WriteZero,
                    "rt-http h2c: peer closed while sending",
                )
            });
        }
        inf.sent += result as u32;
        inf.deadline = Instant::now() + SEND_DEADLINE;
        if inf.sent >= inf.total {
            return Ok(true);
        }
        let buf = self.tx.as_ref().ok_or_else(parked)?.buf_ref(
            0,
            inf.sent as usize,
            (inf.total - inf.sent) as usize,
        );
        let reactor = self.owner.reactor()?;
        reactor.unwatch_op(inf.op);
        inf.op = reactor.submit(Op::Send {
            fd: FdRef::raw(self.owner.fd),
            buf,
        })?;
        reactor.watch_op(inf.op);
        self.owner.set_send(Some(inf.op));
        Ok(false)
    }

    fn flush_send(&mut self, inflight: &mut Option<Inflight>) -> io::Result<()> {
        if inflight.is_some() || self.out.is_empty() {
            return Ok(());
        }
        let n = self
            .tx
            .as_ref()
            .ok_or_else(parked)?
            .slot_size()
            .min(self.out.len());
        {
            let tx = self.tx.as_ref().ok_or_else(parked)?;
            tx.write_at(0, 0, &self.out[..n]);
        }
        self.out.drain(..n);
        let buf = self.tx.as_ref().ok_or_else(parked)?.buf_ref(0, 0, n);
        let reactor = self.owner.reactor()?;
        let op = reactor.submit(Op::Send {
            fd: FdRef::raw(self.owner.fd),
            buf,
        })?;
        reactor.watch_op(op);
        self.owner.set_send(Some(op));
        *inflight = Some(Inflight {
            op,
            total: n as u32,
            sent: 0,
            deadline: Instant::now() + SEND_DEADLINE,
        });
        Ok(())
    }
}

impl TlsLink {
    fn drive(&mut self, driver: &mut H2Client, inflight: &mut Option<Inflight>) -> io::Result<()> {
        if !driver.is_closed() {
            self.client.route_completions(inflight)?;
            self.client.feed()?;
            let plain = self.read_plaintext()?;
            driver.feed(&plain)?;
            let out = driver.take_out();
            if !out.is_empty() {
                self.pending.extend_from_slice(&out);
            }
            self.flush_plain()?;
        }
        self.flush_send(inflight)
    }

    /// Feed buffered plaintext to rustls until it asks for a flush. A full
    /// rustls buffer is normal for large requests: `write` reports `Ok(0)` (or
    /// `WouldBlock`), `flush_send` drains the ciphertext, and the next drive
    /// resumes here with the remainder.
    fn flush_plain(&mut self) -> io::Result<()> {
        while !self.pending.is_empty() {
            match self.client.tls.write(&self.pending) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    self.pending.drain(..n);
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn read_plaintext(&mut self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut buf = [0u8; 16 * 1024];
        loop {
            match self.client.tls.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    fn flush_send(&mut self, inflight: &mut Option<Inflight>) -> io::Result<()> {
        if inflight.is_some() || !self.client.tls.wants_write() {
            return Ok(());
        }
        let mut out = CipherOut::new(self.client.tx.as_ref().ok_or_else(parked)?, 0, 0);
        let slot_size = self.client.tx.as_ref().ok_or_else(parked)?.slot_size();
        while out.offset < slot_size {
            match self.client.tls.write_tls(&mut out) {
                Ok(0) => break,
                Ok(_) => {}
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        if out.offset == 0 {
            return Ok(());
        }
        let buf = self
            .client
            .tx
            .as_ref()
            .ok_or_else(parked)?
            .buf_ref(0, 0, out.offset);
        let reactor = self.client.owner.reactor()?;
        let op = reactor.submit(Op::Send {
            fd: FdRef::raw(self.client.owner.fd),
            buf,
        })?;
        reactor.watch_op(op);
        self.client.owner.set_send(Some(op));
        *inflight = Some(Inflight {
            op,
            total: out.offset as u32,
            sent: 0,
            deadline: Instant::now() + SEND_DEADLINE,
        });
        Ok(())
    }
}
