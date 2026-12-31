use std::ffi::CString;

use io_uring::cqueue;
use io_uring::types::Timespec;

use crate::inner::Inner;
use crate::{ArenaId, BufRef, Completion, OpId, RECVMSG_HEADER_LEN, RECVMSG_NAME_LEN};

/// A kernel-visible `msghdr` for `sendmsg`/`recvmsg`, owning its `iovec` and
/// name buffer inline so their addresses stay valid while the op is in flight.
pub(crate) struct MsgHdr {
    pub(crate) hdr: libc::msghdr,
    pub(crate) iov: [libc::iovec; 1],
    pub(crate) name: Vec<u8>,
}

impl std::fmt::Debug for MsgHdr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MsgHdr")
            .field("name_len", &self.name.len())
            .finish()
    }
}

impl MsgHdr {
    pub(crate) fn new() -> Self {
        // SAFETY: `msghdr`/`iovec` are plain-old-data; a zeroed value is valid.
        Self {
            hdr: unsafe { std::mem::zeroed() },
            iov: [libc::iovec {
                iov_base: std::ptr::null_mut(),
                iov_len: 0,
            }],
            name: Vec::new(),
        }
    }
}

// SAFETY: `MsgHdr` is plain-old-data plus buffers it owns; its raw pointers name
// its own inline `iov`/`name` and arena memory. It moves only together with the
// `Reactor` that owns the ring, so no thread ever shares it.
unsafe impl Send for MsgHdr {}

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
    Send {
        hold: Option<(ArenaId, u32)>,
    },
    SendMsg {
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
        let (op_id, result, flags) = inner.cq_scratch[i];
        let Some(pending) = inner.slab.take_pending(op_id) else {
            // Unknown/internal submission (e.g. buffer provisioning).
            continue;
        };

        let is_accept = matches!(&pending, Pending::Accept);
        let is_recv = matches!(&pending, Pending::RecvMulti | Pending::RecvMsg { .. });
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
                    match recvmsg_payload(inner, arena, slot_size, bid, result) {
                        Some(buf) => {
                            inner.ready.push((op_id, buf));
                            inner.acquire(arena, bid as u32);
                        }
                        None => inner.udp_rearm_scratch.push(bid),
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
            Pending::Send { hold } | Pending::Write { hold } | Pending::SendMsg { hold, .. } => {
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

/// The payload [`BufRef`] of a multishot-`recvmsg` completion: the kernel writes
/// an `io_uring_recvmsg_out` header and the reserved name field ahead of the
/// payload in the same provided buffer, so the payload starts after both.
fn recvmsg_payload(
    inner: &Inner,
    arena: ArenaId,
    slot_size: usize,
    bid: u16,
    result: i32,
) -> Option<BufRef> {
    if result < 0 || slot_size == 0 {
        return None;
    }
    let base = bid as usize * slot_size;
    let payload_start = base
        .checked_add(RECVMSG_HEADER_LEN as usize)?
        .checked_add(RECVMSG_NAME_LEN as usize)?;
    let a = inner.arena(arena)?;
    if payload_start > a.mem.len() {
        return None;
    }
    // SAFETY: `payload_start <= a.mem.len()`, so the 16-byte header is in bounds.
    let header = unsafe {
        std::slice::from_raw_parts(a.mem.as_ptr().add(base), RECVMSG_HEADER_LEN as usize)
    };
    let payload_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    if payload_start + payload_len > a.mem.len() {
        return None;
    }
    Some(BufRef {
        arena,
        offset: payload_start as u32,
        len: payload_len as u32,
    })
}
