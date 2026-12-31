use std::ffi::CString;

use io_uring::cqueue;
use io_uring::types::Timespec;

use crate::inner::Inner;
use crate::msg::{recvmsg_parts, MsgHdr};
use crate::{ArenaId, BufRef, Completion, OpId, RECVMSG_FD_CONTROL_LEN, RECVMSG_NAME_LEN};

/// Owns op state until its completion is reaped. All kernel-pointed data lives
/// in arenas (stable) or the owned `Vec`s/`CString`s/`Box` here.
#[derive(Debug)]
pub(crate) enum Pending {
    Nop,
    Timeout {
        _ts: Box<Timespec>,
    },
    OpenAt {
        _path: CString,
    },
    Read {
        arena: ArenaId,
        slot: u32,
    },
    Write {
        hold: Option<(ArenaId, u32)>,
    },
    Statx {
        arena: ArenaId,
        slot: u32,
        _path: CString,
    },
    Accept,
    RecvMulti,
    RecvOne,
    RecvMsg {
        _msg: Box<MsgHdr>,
    },
    RecvMsgFd {
        _msg: Box<MsgHdr>,
        empty_ok: bool,
    },
    Send {
        hold: Option<(ArenaId, u32)>,
    },
    SendMsg {
        hold: Option<(ArenaId, u32)>,
        _msg: Box<MsgHdr>,
    },
    SendMsgFd {
        hold: Option<(ArenaId, u32)>,
        _msg: Box<MsgHdr>,
    },
    Splice,
    Connect {
        _addr: Vec<u8>,
    },
    WaitFd,
    Cancel,
}

impl Pending {
    /// Return the slot leases this op holds. Used when a submission never
    /// reached the kernel: no CQE will ever arrive to retire them.
    pub(crate) fn release(self, inner: &mut Inner) {
        match self {
            Pending::Read { arena, slot } | Pending::Statx { arena, slot, .. } => {
                inner.release_slot(arena, slot)
            }
            Pending::Write {
                hold: Some((arena, slot)),
            }
            | Pending::Send {
                hold: Some((arena, slot)),
            }
            | Pending::SendMsg {
                hold: Some((arena, slot)),
                ..
            }
            | Pending::SendMsgFd {
                hold: Some((arena, slot)),
                ..
            } => inner.release_slot(arena, slot),
            _ => {}
        }
    }
}

struct Slot {
    gen: u32,
    pending: Option<Pending>,
}

pub(crate) struct Slab {
    slots: Vec<Slot>,
    free: Vec<u32>,
    pub(crate) live: usize,
}

impl Slab {
    pub(crate) fn new(capacity: usize) -> Self {
        Slab {
            slots: Vec::with_capacity(capacity),
            free: Vec::new(),
            live: 0,
        }
    }

    fn pack(gen: u32, idx: u32) -> OpId {
        ((gen as u64) << 32) | idx as u64
    }

    fn unpack(id: OpId) -> (u32, u32) {
        ((id >> 32) as u32, id as u32)
    }

    pub(crate) fn alloc(&mut self) -> OpId {
        self.live += 1;
        if let Some(idx) = self.free.pop() {
            let gen = self.slots[idx as usize].gen;
            debug_assert!(self.slots[idx as usize].pending.is_none());
            return Self::pack(gen, idx);
        }
        let idx = self.slots.len() as u32;
        self.slots.push(Slot {
            gen: 1,
            pending: None,
        });
        Self::pack(1, idx)
    }

    fn slot_mut(&mut self, id: OpId) -> Option<&mut Slot> {
        let (gen, idx) = Self::unpack(id);
        self.slots.get_mut(idx as usize).filter(|s| s.gen == gen)
    }

    pub(crate) fn take_pending(&mut self, id: OpId) -> Option<Pending> {
        self.slot_mut(id).and_then(|s| s.pending.take())
    }

    pub(crate) fn set_pending(&mut self, id: OpId, p: Pending) {
        if let Some(s) = self.slot_mut(id) {
            s.pending = Some(p);
        }
    }

    pub(crate) fn free(&mut self, id: OpId) {
        let (gen, idx) = Self::unpack(id);
        if let Some(s) = self.slots.get_mut(idx as usize) {
            if s.gen == gen {
                s.pending = None;
                s.gen = s.gen.wrapping_add(1);
                self.free.push(idx);
                self.live = self.live.saturating_sub(1);
            }
        }
    }
}

/// Reap the completion queue. Never blocks; on the ring-mapped recv path it
/// performs no syscall.
pub(crate) fn reap(inner: &mut Inner, out: &mut Vec<Completion>) -> usize {
    inner.cq_scratch.clear();
    {
        // Collect first so the completion-queue borrow ends before we touch the
        // rest of the reactor.
        let mut completion = inner.ring.completion();
        for c in &mut completion {
            inner
                .cq_scratch
                .push((c.user_data(), c.result(), c.flags()));
        }
    }

    let mut n = 0;
    for i in 0..inner.cq_scratch.len() {
        let (op_id, mut result, flags) = inner.cq_scratch[i];
        let Some(pending) = inner.slab.take_pending(op_id) else {
            // Unknown/internal submission (e.g. buffer provisioning).
            continue;
        };

        let is_accept = matches!(&pending, Pending::Accept);
        let is_recv = matches!(
            &pending,
            Pending::RecvMulti | Pending::RecvMsg { .. } | Pending::RecvMsgFd { .. }
        );
        let is_wait = matches!(&pending, Pending::WaitFd);
        let keep = (is_accept || is_recv || is_wait) && cqueue::more(flags);

        match &pending {
            Pending::Read { arena, slot } => {
                let (arena, slot) = (*arena, *slot);
                if result >= 0 {
                    let slot_size = inner.arena(arena).map(|a| a.slot).unwrap_or(0);
                    let len = (result as usize).min(slot_size) as u32;
                    // The slot was acquired at submit; ownership of the ref
                    // passes to the caller.
                    inner.ready.push((
                        op_id,
                        BufRef {
                            arena,
                            offset: slot.saturating_mul(slot_size as u32),
                            len,
                        },
                    ));
                } else {
                    inner.release_slot(arena, slot);
                }
            }
            Pending::Statx { arena, slot, .. } => {
                let (arena, slot) = (*arena, *slot);
                if result >= 0 {
                    let slot_size = inner.arena(arena).map(|a| a.slot).unwrap_or(0);
                    inner.ready.push((
                        op_id,
                        BufRef {
                            arena,
                            offset: slot.saturating_mul(slot_size as u32),
                            len: slot_size as u32,
                        },
                    ));
                } else {
                    inner.release_slot(arena, slot);
                }
            }
            Pending::RecvMsg { .. } => {
                if let Some(bid) = cqueue::buffer_select(flags) {
                    let (arena, slot_size) = match inner.udp_recv.as_ref() {
                        Some(r) => (r.arena(), r.slot()),
                        None => (0, 0),
                    };
                    match recvmsg_parts(
                        inner,
                        arena,
                        slot_size,
                        bid,
                        result,
                        RECVMSG_NAME_LEN as usize,
                        0,
                    ) {
                        Some((buf, _, _)) => {
                            inner.ready.push((op_id, buf));
                            inner.acquire(arena, bid as u32);
                        }
                        None => inner.udp_rearm_scratch.push(bid),
                    }
                }
            }
            Pending::RecvMsgFd { empty_ok, .. } => {
                if let Some(bid) = cqueue::buffer_select(flags) {
                    let (arena, slot_size) = match inner.fd_recv.as_ref() {
                        Some(r) => (r.arena(), r.slot()),
                        None => (0, 0),
                    };
                    match recvmsg_parts(
                        inner,
                        arena,
                        slot_size,
                        bid,
                        result,
                        RECVMSG_NAME_LEN as usize,
                        RECVMSG_FD_CONTROL_LEN,
                    ) {
                        Some((buf, fds, cred))
                            if *empty_ok
                                || buf.len > 0
                                || !fds.is_empty()
                                || cred.is_some() =>
                        {
                            result = buf.len as i32;
                            inner.ready.push((op_id, buf));
                            inner.ready_fds.push((op_id, fds));
                            inner.ready_creds.push((op_id, cred));
                            inner.acquire(arena, bid as u32);
                        }
                        Some(_) => {
                            result = 0;
                            inner.fd_rearm_scratch.push(bid);
                        }
                        None => inner.fd_rearm_scratch.push(bid),
                    }
                }
            }
            Pending::RecvMulti => {
                if let Some(bid) = cqueue::buffer_select(flags) {
                    let (arena, slot_size) = match inner.recv.as_ref() {
                        Some(r) => (r.arena(), r.slot()),
                        None => (0, 0),
                    };
                    if result >= 0 && slot_size > 0 {
                        let len = (result as usize).min(slot_size) as u32;
                        inner.ready.push((
                            op_id,
                            BufRef {
                                arena,
                                offset: bid as u32 * slot_size as u32,
                                len,
                            },
                        ));
                        inner.acquire(arena, bid as u32);
                    } else {
                        // Consumed but no data delivered: give it straight back.
                        inner.rearm_scratch.push(bid);
                    }
                }
            }
            Pending::Send { hold }
            | Pending::Write { hold }
            | Pending::SendMsg { hold, .. }
            | Pending::SendMsgFd { hold, .. } => {
                if let Some((arena, slot)) = hold {
                    inner.release_slot(*arena, *slot);
                }
            }
            _ => {}
        }

        if keep {
            inner.slab.set_pending(op_id, pending);
        } else {
            inner.slab.free(op_id);
        }

        out.push(Completion {
            op: op_id,
            result,
            flags,
        });
        n += 1;
    }

    n
}
