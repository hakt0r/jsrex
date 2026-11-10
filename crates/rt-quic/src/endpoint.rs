//! The UDP socket, over `rt-ring` (ADR-0001/0004).
//!
//! Bind is a syscall; every datagram moves through the ring. Inbound packets are
//! the multishot `Op::RecvMsg` (a dedicated provided-buffer group sized for a
//! full datagram), so each lands in an arena as a [`BufRef`] whose source address
//! is read back from the reserved name field. Outbound packets are copied once
//! into a transmit arena slot and submitted as `Op::SendTo { buf: BufRef }`.
//! There is no tokio socket and no `quinn-udp` here — that is the point (ADR-0004).

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::Arc;

use bytes::BytesMut;
use rt_ring::net::{local_addr, recvmsg_source, sockaddr_bytes, udp_bind};
use rt_ring::{BufRef, FdRef, Op, OpId, Reactor, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN};

use crate::arena::TxArena;
use crate::sys;

/// Receive-arena slot: a full datagram plus the kernel's `recvmsg` header and
/// source-name field it writes ahead of the payload.
pub(crate) const RX_SLOT: usize = 65_536 + RECVMSG_HEADER_LEN as usize + RECVMSG_NAME_LEN as usize;
/// Receive slots (power of two): datagrams buffered per drain before backpressure.
pub(crate) const RX_COUNT: usize = 64;
/// Transmit slot: one QUIC datagram (<= path MTU), with slack.
pub(crate) const TX_SLOT: usize = 2_048;
/// Transmit slots (power of two): one in flight per datagram awaiting completion.
pub(crate) const TX_COUNT: usize = 256;

/// `IORING_CQE_F_MORE`: the multishot `RecvMsg` will keep producing completions.
const CQE_F_MORE: u32 = 2;

/// A bound UDP socket driven entirely through the ring.
pub(crate) struct UdpEndpoint {
    reactor: Arc<Reactor>,
    fd: RawFd,
    local: SocketAddr,
    recv_op: OpId,
    recv_live: bool,
    tx: TxArena,
    send_slots: HashMap<OpId, u32>,
    refs: Vec<BufRef>,
    inbox: VecDeque<(BytesMut, SocketAddr)>,
}

impl UdpEndpoint {
    pub(crate) fn bind(reactor: Arc<Reactor>, addr: SocketAddr) -> io::Result<Self> {
        let fd = udp_bind(addr, false)?;
        let local = match local_addr(fd) {
            Ok(local) => local,
            Err(e) => {
                sys::close(fd);
                return Err(e);
            }
        };
        if let Err(e) = reactor.ensure_udp_recv_arena(RX_SLOT, RX_COUNT) {
            sys::close(fd);
            return Err(e);
        }
        let tx = match TxArena::new(Arc::clone(&reactor), TX_SLOT, TX_COUNT) {
            Ok(tx) => tx,
            Err(e) => {
                sys::close(fd);
                return Err(e);
            }
        };
        let recv_op = match reactor.submit(Op::RecvMsg { fd: FdRef::raw(fd) }) {
            Ok(op) => op,
            Err(e) => {
                sys::close(fd);
                return Err(e);
            }
        };
        Ok(Self {
            reactor,
            fd,
            local,
            recv_op,
            recv_live: true,
            tx,
            send_slots: HashMap::new(),
            refs: Vec::new(),
            inbox: VecDeque::new(),
        })
    }

    pub(crate) fn local_addr(&self) -> SocketAddr {
        self.local
    }

    /// Route this tick's completions: collect received datagrams and free the
    /// transmit slots of completed sends. Re-arms the multishot recv if it ended.
    pub(crate) fn tick(&mut self, completions: &[rt_ring::Completion]) -> io::Result<()> {
        for c in completions {
            if c.op == self.recv_op {
                if c.flags & CQE_F_MORE == 0 {
                    self.recv_live = false;
                }
            } else if let Some(slot) = self.send_slots.remove(&c.op) {
                self.tx.free(slot);
            }
        }
        self.collect_recv();
        if !self.recv_live {
            self.rearm()?;
        }
        Ok(())
    }

    fn collect_recv(&mut self) {
        self.refs.clear();
        self.reactor.take_refs_into(self.recv_op, &mut self.refs);
        let refs = std::mem::take(&mut self.refs);
        for r in &refs {
            let arena = self.reactor.arena(r.arena);
            let start = r.offset as usize;
            let end = start + r.len as usize;
            if end <= arena.len() {
                let mut bytes = BytesMut::with_capacity(r.len as usize);
                bytes.extend_from_slice(&arena[start..end]);
                let from = recvmsg_source(arena, *r).unwrap_or_else(dead_addr);
                self.inbox.push_back((bytes, from));
            }
            self.reactor.release(*r);
        }
        self.refs = refs;
    }

    fn rearm(&mut self) -> io::Result<()> {
        self.recv_op = self.reactor.submit(Op::RecvMsg {
            fd: FdRef::raw(self.fd),
        })?;
        self.recv_live = true;
        Ok(())
    }

    /// Take the next received datagram, if any.
    pub(crate) fn next_datagram(&mut self) -> Option<(BytesMut, SocketAddr)> {
        self.inbox.pop_front()
    }

    /// Send one datagram to `dest`; returns `WouldBlock` when the arena is full.
    pub(crate) fn send(&mut self, dest: SocketAddr, bytes: &[u8]) -> io::Result<()> {
        let slot = self.tx.alloc().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "rt-quic: transmit arena exhausted",
            )
        })?;
        if let Err(e) = self.tx.write(slot, bytes) {
            self.tx.free(slot);
            return Err(e);
        }
        let buf = self.tx.buf_ref(slot, bytes.len());
        match self.reactor.submit(Op::SendTo {
            fd: FdRef::raw(self.fd),
            buf,
            addr: sockaddr_bytes(dest),
        }) {
            Ok(op) => {
                self.send_slots.insert(op, slot);
                Ok(())
            }
            Err(e) => {
                self.tx.free(slot);
                Err(e)
            }
        }
    }

    /// Whether a transmit slot is free (checked before producing a datagram, so a
    /// produced-and-unsendable packet is never dropped).
    pub(crate) fn can_send(&self) -> bool {
        self.tx.has_free()
    }
}

impl Drop for UdpEndpoint {
    fn drop(&mut self) {
        let _ = self.reactor.submit(Op::Cancel {
            target: self.recv_op,
        });
        self.reactor.unwatch_op(self.recv_op);
        sys::close(self.fd);
    }
}

fn dead_addr() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], 0))
}
